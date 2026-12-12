//! Chosen tracks of an MP4 file into a Matroska file: each described as Matroska describes it
//! ([`describe`]), the file's chapter list as one edition, and the samples in decode-time order
//! across the tracks, as a Matroska muxer interleaves them, each at its presentation time in
//! milliseconds on the movie's timeline ([`timing`]).
//!
//! Audio is cut as its edit list or gapless note says, as ffmpeg's copies cut it
//! (`docs/observations/mp4-to-matroska.md`): what's before the media shown is the track's codec
//! delay, a frame running past the end (where its samples end, or the edit list or note says)
//! carries the rest of a whole frame as DiscardPadding where its codec pads its last frame
//! (lossy codecs; FLAC's, ALAC's and TrueHD's is shorter instead), and frames starting past an
//! edit list's end are left out (past a gapless note's, they're kept, wholly padding). A first
//! or last frame lasting other than the track's default duration says how long it lasts. Video
//! keeps every frame, as a later one may be needed to decode an earlier.

use std::io::{Seek, Write};
use std::iter::Peekable;

use pieria_core::{Buffered, Error, Limits, Source, read_exact_at};
use pieria_mkv::{ChapterTitle, Contents, Edition, Frame, Lace, Track, WriteError, Writer};
use pieria_mp4::{Movie, Sample, Samples, TimeRun};
use pieria_probe::{Codec, Details, Report};

use super::describe::{self, commonest, describe, ns_rounded};
use timing::{Timing, length, timing};

mod timing;

/// A Matroska tick, one millisecond: ffmpeg's, so the times it gives a copy are the same.
const TICK_NS: u64 = 1_000_000;

/// One track being copied: where its samples are, and how its times move.
struct Copied<'a> {
    id: u32,
    number: u64,
    timescale: u32,
    timing: Timing,
    /// Its codec delay in Matroska ticks, which its blocks' times carry.
    delay: i64,
    /// For audio, the ticks a frame lasts (its default duration).
    frame: Option<u64>,
    /// Whether its codec's frames all decode to a frame's samples, an encoder padding the last,
    /// so a frame running past the end carries padding; a lossless codec's last frame is
    /// shorter instead.
    pads: bool,
    /// Where the media shown ends, in its ticks: where its samples end, or earlier where its
    /// edit list or gapless note says.
    end: u64,
    /// Where its sample tables' samples end, in its ticks: the last one's end.
    table_end: u64,
    /// How many samples it has, in its tables and fragments.
    count: u64,
    samples: Peekable<Samples<'a>>,
}

impl Copied<'_> {
    /// When `sample` is decoded on the movie's timeline, in nanoseconds.
    fn decode_ns(&self, sample: &Sample) -> i128 {
        let ticks = i128::from(sample.decode_time) + i128::from(self.timing.shift);
        ticks * 1_000_000_000 / i128::from(self.timescale.max(1))
    }

    /// `ticks` of the track's clock in Matroska ticks, to the nearest, halves away from zero.
    fn in_ticks(&self, ticks: i128) -> i64 {
        rounded(
            ticks * 1_000_000_000,
            i128::from(self.timescale.max(1)) * i128::from(TICK_NS),
        )
    }

    /// `sample`, lasting `duration` ticks, as a Matroska frame without its bytes: at its
    /// presentation time on the timeline plus the codec delay, as ffmpeg times its blocks. None
    /// for audio starting where the media shown has ended.
    fn frame(&self, sample: &Sample, duration: u64) -> Option<Frame> {
        let at = sample.presentation_time;
        let timestamp = self
            .in_ticks(i128::from(at) + i128::from(self.timing.shift))
            .saturating_add(self.delay);
        let mut frame = Frame {
            track: self.number,
            timestamp,
            keyframe: sample.sync,
            duration: None,
            lace: Lace { index: 0, count: 1 },
            discard_padding: None,
            additions: Vec::new(),
            data: Vec::new(),
        };
        if let Some(full) = self.frame {
            let end = i64::try_from(self.end).unwrap_or(i64::MAX);
            if self.timing.edited && at >= end {
                return None;
            }
            frame.duration = self.block_duration(sample, duration, full);
            // What of a whole frame runs past the end is padding.
            let past = at.saturating_add_unsigned(full).saturating_sub(end);
            if past > 0 && self.pads {
                let padding = past.unsigned_abs().min(full);
                let ns = ns_rounded(padding, u64::from(self.timescale));
                frame.discard_padding = i64::try_from(ns).ok();
            }
        }
        Some(frame)
    }
}

impl Copied<'_> {
    /// How long an audio frame `sample`, lasting `duration` ticks where most last `full`, says
    /// it lasts, in Matroska ticks: only a first or last frame says, where its time table gives
    /// it other than `full`, as ffmpeg's copies of AAC say; a frame in the middle lasts the
    /// default, its table's few ticks more or less being a muxer's rounding.
    fn block_duration(&self, sample: &Sample, duration: u64, full: u64) -> Option<u64> {
        let edge = sample.number == 1 || u64::from(sample.number) == self.count;
        (edge && duration != full)
            .then(|| u64::try_from(self.in_ticks(i128::from(duration))).ok())
            .flatten()
    }
}

/// Copies the streams of `report` at the places `streams` gives, from the MP4 file `movie`
/// describes, into a Matroska file written to `out`. Within `limits`.
pub(super) fn copy<S: Source + ?Sized, W: Write + Seek>(
    source: &S,
    movie: &Movie,
    report: &Report,
    streams: &[usize],
    out: W,
    limits: &Limits,
) -> Result<W, WriteError> {
    let (tracks, mut copied) = prepare(source, movie, report, streams, limits)?;
    let chapters = chapters(report);
    let contents = contents(&tracks, &chapters);
    let mut writer = Writer::new(out, &contents, limits)?;
    write_tables(source, &mut copied, &mut writer, limits)?;
    write_fragments(source, movie, &copied, &mut writer, limits)?;
    writer.finish()
}

/// Each chosen stream as a Matroska track numbered from 1, and where its samples are.
fn prepare<'m, S: Source + ?Sized>(
    source: &S,
    movie: &'m Movie,
    report: &Report,
    streams: &[usize],
    limits: &Limits,
) -> Result<(Vec<Track>, Vec<Copied<'m>>), Error> {
    let matrices = pieria_mp4::matrices(source, limits)?;
    let fragment_times = fragment_times(source, movie, limits)?;
    let mut tracks = Vec::with_capacity(streams.len());
    let mut copied = Vec::with_capacity(streams.len());
    for (number, &index) in (1u64..).zip(streams) {
        let stream = report
            .streams
            .get(index)
            .ok_or(invalid("a stream not in the file"))?;
        let track = movie
            .tracks
            .iter()
            .find(|t| u64::from(t.id) == stream.id)
            .ok_or(invalid("a track the movie doesn't have"))?;
        let table = &track.sample_tables.times;
        let fragments = fragment_times.iter().find(|f| f.track == track.id);
        let times = match fragments {
            Some(f) => [table.as_slice(), &f.times].concat(),
            None => table.clone(),
        };
        // Where its media ends: its tables' samples start at 0, its fragments where they say.
        let media_end = fragments.map_or(0, |f| f.end).max(length(table));
        let timing = timing(movie, track, &stream.codec, &times)?;
        let audio = matches!(stream.details, Details::Audio(_));
        // Only a picture is turned; a sound track's matrix means nothing.
        let rotation = match matrices.iter().find(|m| m.track == track.id) {
            Some(m) if matches!(stream.details, Details::Video(_)) => m.rotation().ok_or(
                unsupported("a display matrix that does more than turn the picture"),
            )?,
            _ => 0,
        };
        let mut samples = pieria_mp4::samples(&track.sample_tables)?.peekable();
        let first = first_bytes(source, samples.peek(), movie, track, limits)?;
        let described = describe(
            &describe::Source {
                track,
                stream,
                times: &times,
                rotation,
                first: &first,
                media_time: timing.start,
            },
            number,
        )?;
        copied.push(Copied {
            id: track.id,
            number,
            timescale: track.timescale,
            timing,
            delay: rounded(i128::from(described.codec_delay_ns), i128::from(TICK_NS)),
            frame: audio.then(|| commonest(&times).map(u64::from)).flatten(),
            pads: padded(&stream.codec),
            end: timing.end.map_or(media_end, |e| e.min(media_end)),
            table_end: length(table),
            count: times.iter().map(|r| u64::from(r.count)).sum(),
            samples,
        });
        tracks.push(described);
    }
    Ok((tracks, copied))
}

/// Whether `codec`'s frames each decode to the same number of samples, an encoder padding the
/// last: the lossy codecs copied. FLAC's, ALAC's and TrueHD's last frame is shorter instead.
fn padded(codec: &Codec) -> bool {
    matches!(
        codec,
        Codec::Aac
            | Codec::Opus
            | Codec::Ac3
            | Codec::Eac3
            | Codec::Dts
            | Codec::Mp3
            | Codec::Mp2
            | Codec::Mp1
    )
}

fn contents<'a>(tracks: &'a [Track], chapters: &'a [Edition]) -> Contents<'a> {
    Contents {
        timestamp_scale: TICK_NS,
        title: None,
        date_utc_ns: None,
        duration_ns: None,
        segment_uuid: None,
        prev_uuid: None,
        next_uuid: None,
        tracks,
        chapters,
        tags: &[],
    }
}

/// What a fragmented track's fragments hold, which its tables don't give.
struct Fragmented {
    track: u32,
    /// Its samples' durations, as runs of equal durations.
    times: Vec<TimeRun>,
    /// Where its last sample ends, in its ticks.
    end: u64,
}

/// What each fragmented track's fragments hold, within `limits`.
fn fragment_times<S: Source + ?Sized>(
    source: &S,
    movie: &Movie,
    limits: &Limits,
) -> Result<Vec<Fragmented>, Error> {
    let mut out: Vec<Fragmented> = Vec::new();
    if !movie.fragmented {
        return Ok(out);
    }
    let mut runs = 0u64;
    for f in pieria_mp4::fragments(source, movie, limits) {
        let f = f?;
        let at = match out.iter().position(|t| t.track == f.track) {
            Some(at) => at,
            None => {
                out.push(Fragmented {
                    track: f.track,
                    times: Vec::new(),
                    end: 0,
                });
                out.len() - 1
            }
        };
        let Some(Fragmented { times, end, .. }) = out.get_mut(at) else {
            continue;
        };
        *end = (*end).max(f.sample.decode_time.saturating_add(u64::from(f.duration)));
        match times.last_mut() {
            Some(run) if run.duration == f.duration => run.count = run.count.saturating_add(1),
            _ => {
                runs += 1;
                limits.elements(runs, f.sample.offset)?;
                times.push(TimeRun {
                    count: 1,
                    duration: f.duration,
                });
            }
        }
    }
    Ok(out)
}

/// The samples of the movie atom's tables, each track's next taken in turn by the earliest
/// decode time, the first track listed first among equals. Each track reads through a window of
/// its own, as its samples lie together in the file but apart from the other tracks'.
fn write_tables<S: Source + ?Sized, W: Write + Seek>(
    source: &S,
    copied: &mut [Copied<'_>],
    writer: &mut Writer<W>,
    limits: &Limits,
) -> Result<(), WriteError> {
    let windows: Vec<Buffered<'_, S>> = copied.iter().map(|_| Buffered::new(source)).collect();
    while let Some(i) = earliest(copied)? {
        let Some(c) = copied.get_mut(i) else {
            return Ok(());
        };
        let Some(Ok(sample)) = c.samples.next() else {
            continue;
        };
        // A sample lasts until the next is decoded; the last, until the tables end.
        let next = match c.samples.peek() {
            Some(Ok(n)) => n.decode_time,
            _ => c.table_end,
        };
        let Some(window) = windows.get(i) else {
            return Ok(());
        };
        if let Some(frame) = c.frame(&sample, next.saturating_sub(sample.decode_time)) {
            writer.frame(with_data(window, frame, &sample, limits)?)?;
        }
    }
    Ok(())
}

/// The track whose next sample is decoded first, if any has one left.
fn earliest(copied: &mut [Copied<'_>]) -> Result<Option<usize>, Error> {
    let mut next: Option<(usize, i128)> = None;
    for (i, c) in copied.iter_mut().enumerate() {
        let sample = match c.samples.peek() {
            Some(Ok(s)) => *s,
            Some(Err(_)) => return c.samples.next().transpose().map(|_| None),
            None => continue,
        };
        let at = c.decode_ns(&sample);
        if next.is_none_or(|(_, best)| at < best) {
            next = Some((i, at));
        }
    }
    Ok(next.map(|(i, _)| i))
}

/// The samples of the movie's fragments, in the order the file holds them.
fn write_fragments<S: Source + ?Sized, W: Write + Seek>(
    source: &S,
    movie: &Movie,
    copied: &[Copied<'_>],
    writer: &mut Writer<W>,
    limits: &Limits,
) -> Result<(), WriteError> {
    if !movie.fragmented {
        return Ok(());
    }
    let window = Buffered::new(source);
    for f in pieria_mp4::fragments(source, movie, limits) {
        let f = f?;
        let Some(c) = copied.iter().find(|c| c.id == f.track) else {
            continue;
        };
        if let Some(frame) = c.frame(&f.sample, u64::from(f.duration)) {
            writer.frame(with_data(&window, frame, &f.sample, limits)?)?;
        }
    }
    Ok(())
}

/// `frame` with `sample`'s bytes, read from `source`.
fn with_data<S: Source + ?Sized>(
    source: &S,
    mut frame: Frame,
    sample: &Sample,
    limits: &Limits,
) -> Result<Frame, Error> {
    let len = limits.allocation(u64::from(sample.size), sample.offset)?;
    frame.data = pieria_core::buffers::take(len);
    read_exact_at(source, sample.offset, &mut frame.data)?;
    Ok(frame)
}

/// The first few bytes of a track's first sample, from its tables or its first fragment: what
/// MPEG audio's layer is told by. Empty for a track without samples.
fn first_bytes<S: Source + ?Sized>(
    source: &S,
    first: Option<&Result<Sample, Error>>,
    movie: &Movie,
    track: &pieria_mp4::Track,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    let sample = match first {
        Some(Ok(s)) => Some(*s),
        Some(Err(_)) | None if movie.fragmented => pieria_mp4::fragments(source, movie, limits)
            .filter_map(Result::ok)
            .find(|f| f.track == track.id)
            .map(|f| f.sample),
        _ => None,
    };
    let Some(sample) = sample else {
        return Ok(Vec::new());
    };
    let mut head = vec![0; usize::try_from(sample.size.min(4)).unwrap_or(0)];
    read_exact_at(source, sample.offset, &mut head)?;
    Ok(head)
}

/// The file's chapter list, if it has one, as one edition shown by default, its chapters
/// numbered from 1 and titled in no language, as ffmpeg's copies give them.
fn chapters(report: &Report) -> Vec<Edition> {
    if report.chapters.is_empty() {
        return Vec::new();
    }
    let chapters = (1u64..)
        .zip(&report.chapters)
        .map(|(uid, c)| pieria_mkv::Chapter {
            uid,
            start_ns: c.start_ns,
            end_ns: c.end_ns,
            hidden: false,
            segment_uuid: None,
            titles: c
                .title
                .iter()
                .map(|t| ChapterTitle {
                    text: t.clone(),
                    language: "und".to_owned(),
                })
                .collect(),
            chapters: Vec::new(),
        })
        .collect();
    vec![Edition {
        uid: None,
        default: true,
        ordered: false,
        chapters,
    }]
}

/// `n / d` to the nearest, halves away from zero; `d` must be positive.
fn rounded(n: i128, d: i128) -> i64 {
    let half = d / 2;
    let q = if n >= 0 {
        (n + half) / d
    } else {
        (n - half) / d
    };
    i64::try_from(q).unwrap_or(if q < 0 { i64::MIN } else { i64::MAX })
}

fn invalid(what: &'static str) -> Error {
    Error::Invalid { at: 0, what }
}

fn unsupported(what: &'static str) -> Error {
    Error::Unsupported { at: 0, what }
}

#[cfg(test)]
mod tests;
