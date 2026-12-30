//! An audio track of an MP4 or QuickTime file, its samples decoded in file order, cut to its
//! edit list as ffmpeg cuts decoded audio (`docs/observations/audio-decoding.md`): from the
//! edit's start, and to its end by the sample tables' times. Opus without an edit list starts
//! after its header's pre-skip (`docs/observations/opus-in-containers.md`).

use std::ops::ControlFlow;

use pieria_core::{Buffered, Error, Limits, Source, Threads, read_exact_at};
use pieria_mp4::{EntryKind, Gapless, Movie, Track};
use pieria_probe::Codec;

use crate::frames::{Frames, Tally};
use crate::sink::{Each, Placed, Sink, Time, Trim};
use crate::window::Seek;
use crate::{speakers, unsupported};

/// How many bytes of PCM samples to read at once.
const PCM_READ: usize = 128 * 1024;

/// Decodes track `id` of the MP4 or QuickTime file in `source`, whose codec is `codec`, and
/// says how many samples per channel it handed out. ALAC decodes on `threads` threads. Where
/// `seek` gives a time, a track whose sample tables hold its samples is read from the last
/// sample decoded at or before it.
pub(crate) fn decode<S: Source + Sync + ?Sized>(
    file: &S,
    id: u64,
    codec: &Codec,
    limits: &Limits,
    threads: Threads,
    seek: &Seek<'_>,
    each: &mut Each<'_>,
) -> Result<u64, Error> {
    let source = file;
    let movie = pieria_mp4::read(source, limits)?;
    let track = movie
        .tracks
        .iter()
        .find(|t| u64::from(t.id) == id)
        .ok_or(Error::Invalid {
            at: 0,
            what: "a track the movie doesn't have",
        })?;
    let (mut frames, rate, pcm_frame) = frames(track, codec, limits)?;
    // Apple's note of priming and padding counts for the AAC track it follows, where no edit
    // list says where the audio starts (`docs/observations/m4a-gapless.md`).
    let gapless = movie
        .gapless
        .filter(|g| *codec == Codec::Aac && g.track == Some(track.id));
    let edit = Edit::of(&movie, track, gapless);
    let samples = |ticks: u64| in_samples(ticks, rate, track.timescale);
    let skip = match opus_pre_skip(track, codec)? {
        // Opus's pre-skip counts only where no edit says where the audio starts.
        Some(pre_skip) if track.edits.iter().all(|e| e.media_time.is_none()) => pre_skip,
        _ => samples(edit.start),
    };
    let source = Buffered::new(source);
    let mut tally = Tally::default();
    let handed_out = match pcm_frame {
        Some(_) if movie.fragmented => return Err(unsupported("PCM in a fragmented movie")),
        Some(frame) => {
            // PCM's samples are its frames: what the edit keeps is exact.
            let keep = edit.end.map(|end| samples(end.saturating_sub(edit.start)));
            let mut sink = Sink::new(each, Trim { skip, keep });
            seek.tell(&mut sink);
            pcm(
                &source,
                track,
                frame,
                &mut frames,
                &mut sink,
                &mut tally,
                limits,
            )?;
            sink.samples
        }
        None => {
            let (start, empty_ns) = seek_start(seek, &movie, track, edit.start)?;
            frames.seek_dts(start.is_some());
            let mut sink = Sink::new(each, Trim::from_start(skip, start.is_none()));
            seek.tell(&mut sink);
            sink.delayed(skip);
            let per_tick = f64::from(rate) / f64::from(track.timescale.max(1));
            let late = empty_ns as f64 * f64::from(rate) / 1e9;
            let placed = |decode_time: u64| Placed {
                at: (decode_time as f64 - edit.start as f64) * per_tick + late,
                within: 0.0,
                frames_from: None,
            };
            // HE-AAC decodes at twice the rate the sample entry gives in Apple's files.
            if *codec == Codec::Aac {
                sink.counted_at(rate);
            }
            let cut_to_tables = matches!(codec, Codec::Ac3 | Codec::Eac3 | Codec::Mp3 | Codec::Aac);
            if let Some(config) = frames.alac_config().filter(|_| threads.get() > 1) {
                // Read on a thread of its own, so through a buffer of its own.
                let read = |feed: &mut crate::alac::Read<'_>| {
                    let source = Buffered::new(file);
                    pieria_mp4::each_sample(&source, &movie, &[track.id], start, limits, |s| {
                        let from = s.sample.decode_time;
                        if edit.end.is_some_and(|end| from >= end) {
                            return Ok(ControlFlow::Break(()));
                        }
                        // As below: what passes the edit's end is cut.
                        let to = from.saturating_add(u64::from(s.duration));
                        let past = samples(edit.end.map_or(0, |end| to.saturating_sub(end)));
                        Ok(if feed(s.data, past, Some(placed(from))) {
                            ControlFlow::Continue(())
                        } else {
                            ControlFlow::Break(())
                        })
                    })
                };
                crate::alac::decode(config, limits, threads, &mut sink, &mut tally, read)?;
                return finish(sink.samples, tally, gapless, track, movie.fragmented);
            }
            pieria_mp4::each_sample(&source, &movie, &[track.id], start, limits, |s| {
                let from = s.sample.decode_time;
                if edit.end.is_some_and(|end| from >= end) {
                    return Ok(ControlFlow::Break(()));
                }
                if seek.from_ns.is_some() {
                    sink.place(placed(from));
                }
                sink.time(Some(Time::of_ticks(from, track.timescale)));
                frames.place_at_time(from, track.timescale);
                // The part of the sample past the edit's end, by the tables' times, is dropped
                // from what it decodes to. AC-3's frames last 1,536 samples and AAC's 1,024, which
                // ffmpeg knows from the codec: one the tables say is shorter, as an encoder's
                // last, is cut to that. Other codecs keep what a frame decodes to past its time
                // in the tables.
                let to = from.saturating_add(u64::from(s.duration));
                let past = samples(edit.end.map_or(0, |end| to.saturating_sub(end)));
                let most =
                    cut_to_tables.then(|| samples(u64::from(s.duration)).saturating_sub(past));
                sink.cut_next(if cut_to_tables { 0 } else { past }, most);
                let flow = frames.packet(&s.data, &mut sink, &mut tally);
                sink.cut_next(0, None);
                pieria_core::buffers::give(s.data);
                flow
            })?;
            sink.samples
        }
    };
    finish(handed_out, tally, gapless, track, movie.fragmented)
}

/// What a track's decode gives, once its frames are through: the samples handed out, or the
/// error for a track in which no frame decoded or whose cuts leave nothing.
fn finish(
    handed_out: u64,
    tally: Tally,
    gapless: Option<Gapless>,
    track: &Track,
    fragmented: bool,
) -> Result<u64, Error> {
    let decoded = tally.decoded;
    tally.verdict()?;
    // A note's priming past the end of a fragmented track, whose length isn't known before.
    let from_note = gapless.is_some() && track.edits.iter().all(|e| e.media_time.is_none());
    if from_note && fragmented && handed_out == 0 && decoded > 0 {
        return Err(Error::Invalid {
            at: 0,
            what: "an MP4 track whose cuts leave no audio",
        });
    }
    Ok(handed_out)
}

/// The decoder for `track`, its sample rate, and for PCM the bytes of one sample of every
/// channel.
fn frames(
    track: &Track,
    codec: &Codec,
    limits: &Limits,
) -> Result<(Frames, u32, Option<usize>), Error> {
    let entry = track
        .entries
        .first()
        .ok_or(unsupported("a track without a sample description"))?;
    let EntryKind::Audio {
        channels,
        sample_size,
        sample_rate,
    } = entry.kind
    else {
        return Err(unsupported("an audio track without a sound description"));
    };
    // The description's rate holds 16 bits: for a track at 88.2 or 96 kHz, ffmpeg (and
    // `pieria-fmp4`) write the rate halved until it fits there and the whole rate as the time
    // scale, which then counts. A description giving any other rate counts as it is.
    let rate = if sample_rate > 0 && sample_rate != fitted(track.timescale) {
        sample_rate
    } else {
        track.timescale
    };
    let frames = match codec {
        Codec::Flac => {
            let dfla = entry
                .atom(b"dfLa")
                .ok_or(unsupported("FLAC without its dfLa atom"))?;
            let info = pieria_headers::flac::parse_dfla(dfla)?;
            let order = speakers::xiph(info.channels);
            let decoder = pieria_flac::FrameDecoder::new(Some(info), *limits);
            return Ok((Frames::Flac(decoder, order), info.sample_rate, None));
        }
        Codec::Pcm => {
            // `enda`'s flag, nonzero for little-endian samples (QuickTime File Format).
            let little = entry
                .atom(b"enda")
                .is_some_and(|d| d.iter().any(|&b| b != 0));
            let encoding = pieria_pcm::tracks::quicktime(entry.format.0, sample_size, little)
                .ok_or(unsupported("an MP4 PCM format Pieria doesn't read"))?;
            let channels = u8::try_from(channels)
                .ok()
                .filter(|&c| c > 0)
                .ok_or(unsupported("a PCM track's channel count"))?;
            let decoder = pieria_pcm::Decoder::new(encoding, channels, rate, *limits);
            let frame = usize::from(channels) * usize::from(encoding.bytes());
            return Ok((
                Frames::Pcm(decoder, speakers::unknown(channels)),
                rate,
                Some(frame),
            ));
        }
        Codec::Ac3 | Codec::Eac3 => Frames::ac3(),
        Codec::Dts => Frames::dts(),
        Codec::TrueHd => Frames::truehd(),
        Codec::Mp3 | Codec::Mp2 | Codec::Mp1 => Frames::mp3(),
        Codec::Alac => {
            let atom = entry
                .atom(b"alac")
                .ok_or(unsupported("ALAC without its alac atom"))?;
            let config = pieria_alac::Config::from_atom(atom)?;
            return Ok((Frames::alac(config, limits), config.sample_rate, None));
        }
        Codec::Opus => {
            let dops = entry
                .atom(b"dOps")
                .ok_or(unsupported("Opus without its dOps atom"))?;
            let frames = Frames::opus(&pieria_headers::opus::parse_dops(dops)?)?;
            return Ok((frames, pieria_opus::SAMPLE_RATE, None));
        }
        Codec::Aac => {
            let esds = entry
                .atom(b"esds")
                .ok_or(unsupported("AAC without its esds atom"))?;
            let config = pieria_headers::esds::parse_esds(esds)?
                .decoder_specific_info
                .ok_or(unsupported("AAC without its setup data"))?;
            Frames::aac(&config)?
        }
        _ => return Err(unsupported("a codec Pieria doesn't decode")),
    };
    Ok((frames, rate, None))
}

/// Where a seek starts reading `track` of `movie`, if it does, and how late the track's leading
/// empty edits start it on the movie's timeline, in nanoseconds.
fn seek_start(
    seek: &Seek<'_>,
    movie: &Movie,
    track: &Track,
    edit_start: u64,
) -> Result<(Option<u64>, u64), Error> {
    let empty_ns = leading_empty_ns(movie, track);
    let start = match seek.read_from_ns() {
        Some(ns) if !movie.fragmented => {
            sample_before(track, ns.saturating_sub(empty_ns), edit_start)?
        }
        _ => None,
    };
    Ok((start, empty_ns))
}

/// How long `track`'s leading empty edits last, in nanoseconds of the movie's time.
fn leading_empty_ns(movie: &Movie, track: &Track) -> u64 {
    let ticks: u64 = track
        .edits
        .iter()
        .take_while(|e| e.media_time.is_none())
        .map(|e| e.duration)
        .fold(0, u64::saturating_add);
    let ns = u128::from(ticks) * 1_000_000_000 / u128::from(movie.timescale.max(1));
    u64::try_from(ns).unwrap_or(u64::MAX)
}

/// Where the last sample of `track` decoded at or before `ns` nanoseconds of its media after
/// `edit_start` (in its ticks) starts in the file; `None` where that is its first.
fn sample_before(track: &Track, ns: u64, edit_start: u64) -> Result<Option<u64>, Error> {
    let ticks = u128::from(ns) * u128::from(track.timescale) / 1_000_000_000;
    let ticks = u64::try_from(ticks)
        .unwrap_or(u64::MAX)
        .saturating_add(edit_start);
    let mut found = None;
    for sample in pieria_mp4::samples(&track.sample_tables)? {
        let sample = sample?;
        if sample.decode_time > ticks {
            break;
        }
        if sample.number > 1 {
            found = Some(sample.offset);
        }
    }
    Ok(found)
}

/// The pre-skip of an Opus track's `dOps` atom; `None` for other codecs.
fn opus_pre_skip(track: &Track, codec: &Codec) -> Result<Option<u64>, Error> {
    if *codec != Codec::Opus {
        return Ok(None);
    }
    let dops = track.entries.first().and_then(|e| e.atom(b"dOps"));
    let dops = dops.ok_or(unsupported("Opus without its dOps atom"))?;
    Ok(Some(u64::from(
        pieria_headers::opus::parse_dops(dops)?.pre_skip,
    )))
}

/// What a track's edit list keeps, in the media's ticks: its first edit that shows media,
/// from where that starts in the media for as long as it lasts. Empty edits before it and
/// edits after it are left out. A track without one keeps everything, or for AAC with Apple's
/// gapless note, everything between its priming and its padding, as ffmpeg keeps it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Edit {
    start: u64,
    end: Option<u64>,
}

impl Edit {
    fn of(movie: &Movie, track: &Track, gapless: Option<Gapless>) -> Self {
        let Some(edit) = track.edits.iter().find(|e| e.media_time.is_some()) else {
            let Some(note) = gapless else {
                return Self {
                    start: 0,
                    end: None,
                };
            };
            let total = track.sample_tables.times.iter().fold(0u64, |t, run| {
                t.saturating_add(u64::from(run.count) * u64::from(run.duration))
            });
            // A fragmented movie's tables don't give its length: as ffmpeg does, only the
            // priming counts there.
            let total = (!movie.fragmented).then_some(total);
            return Self::noted(note, total);
        };
        let start = edit.media_time.unwrap_or(0);
        let ticks = in_samples(edit.duration, track.timescale, movie.timescale);
        // A fragmented movie's edit is written before its length is known: 0 is all there is
        // (`docs/observations/mp4-fragments.md`).
        let known = !(movie.fragmented && edit.duration == 0);
        Self {
            start,
            end: known.then_some(start.saturating_add(ticks)),
        }
    }
}

impl Edit {
    /// What Apple's note keeps of a track `total` ticks long (unknown in a fragmented movie),
    /// as ffmpeg takes it: priming of 16,384 or more is ignored, and so is padding of the
    /// whole track or more, or of a track of unknown length. Where what's left would be
    /// nothing, ffmpeg gives no samples; the note is ignored instead, so a job never succeeds
    /// on no audio.
    fn noted(note: Gapless, total: Option<u64>) -> Self {
        let priming = Some(u64::from(note.priming))
            .filter(|&p| p < PRIMING_LIMIT)
            .unwrap_or(0);
        let Some(total) = total else {
            return Self {
                start: priming,
                end: None,
            };
        };
        let padding = Some(u64::from(note.padding))
            .filter(|&p| p < total)
            .unwrap_or(0);
        if priming.saturating_add(padding) >= total {
            return Self {
                start: 0,
                end: None,
            };
        }
        Self {
            start: priming,
            end: Some(total - padding),
        }
    }
}

/// The least priming in Apple's note that ffmpeg ignores (measured).
const PRIMING_LIMIT: u64 = 16_384;

/// What a sound description's 16-bit rate holds for a time scale past 65535, as ffmpeg writes
/// it: the time scale halved until it fits. 0 for a time scale that fits as it is.
fn fitted(timescale: u32) -> u32 {
    if timescale <= u32::from(u16::MAX) {
        return 0;
    }
    let mut rate = timescale;
    while rate > u32::from(u16::MAX) {
        rate /= 2;
    }
    rate
}

/// `ticks` at `per_second` ticks a second, as the nearest whole number at `rate` a second.
fn in_samples(ticks: u64, rate: u32, per_second: u32) -> u64 {
    let per_second = u128::from(per_second.max(1));
    let samples = (u128::from(ticks) * u128::from(rate) + per_second / 2) / per_second;
    u64::try_from(samples).unwrap_or(u64::MAX)
}

/// The samples of a PCM track in its tables, read together where they follow one another in
/// the file, up to [`PCM_READ`] bytes at a time unless a sample is larger. A sample must hold whole frames of `frame` bytes:
/// QuickTime's oldest descriptions, which count a sample as a byte, are refused.
fn pcm<S: Source + ?Sized>(
    source: &S,
    track: &Track,
    frame: usize,
    frames: &mut Frames,
    sink: &mut Sink<'_, '_>,
    tally: &mut Tally,
    limits: &Limits,
) -> Result<(), Error> {
    let mut buffer = Vec::new();
    // The run being gathered: where it starts and how long it is.
    let mut run: Option<(u64, usize)> = None;
    let mut flush = |run: &mut Option<(u64, usize)>| -> Result<bool, Error> {
        let Some((at, len)) = run.take() else {
            return Ok(true);
        };
        buffer.resize(limits.allocation(len as u64, at)?, 0);
        read_exact_at(source, at, &mut buffer)?;
        Ok(frames.packet(&buffer, sink, tally)?.is_continue())
    };
    for sample in pieria_mp4::samples(&track.sample_tables)? {
        let sample = sample?;
        let size = sample.size as usize;
        if !size.is_multiple_of(frame.max(1)) {
            return Err(unsupported("PCM samples that aren't whole frames"));
        }
        let joins = run.is_some_and(|(at, len)| {
            at.saturating_add(len as u64) == sample.offset && len + size <= PCM_READ
        });
        if joins {
            if let Some((_, len)) = run.as_mut() {
                *len += size;
            }
            continue;
        }
        if !flush(&mut run)? {
            return Ok(());
        }
        run = Some((sample.offset, size));
    }
    flush(&mut run)?;
    Ok(())
}
