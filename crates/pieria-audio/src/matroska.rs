//! An audio track of a Matroska or WebM file, its blocks' frames decoded in file order, with its
//! codec delay dropped from the start and a block's DiscardPadding from its end, as ffmpeg drops
//! them (`docs/observations/audio-decoding.md`); for Opus, the header's pre-skip where the track
//! gives no codec delay (`docs/observations/opus-in-containers.md`).

use std::ops::ControlFlow;

use pieria_core::{Error, Limits, Source, Threads};
use pieria_headers::latm;
use pieria_headers::opus::parse_opus_head;
use pieria_mkv::Track;
use pieria_probe::Codec;

use crate::frames::{Frames, Place, Tally};
use crate::sink::{Each, Placed, Sink, Time, Trim};
use crate::window::Seek;
use crate::{speakers, unsupported};

/// Decodes track `number` of the Matroska file in `source`, whose codec is `codec`, and says
/// how many samples per channel it handed out. ALAC decodes on `threads` threads. Where `seek`
/// gives a time and the file has cues, reading starts at the last cluster a cue puts before it.
pub(crate) fn decode<S: Source + Sync + ?Sized>(
    source: &S,
    number: u64,
    codec: &Codec,
    limits: &Limits,
    threads: Threads,
    seek: &Seek<'_>,
    each: &mut Each<'_>,
) -> Result<u64, Error> {
    let mkv = pieria_mkv::read(source, limits)?;
    let track = mkv
        .tracks
        .iter()
        .find(|t| t.number == number)
        .ok_or(Error::Invalid {
            at: 0,
            what: "a track the file doesn't have",
        })?;
    let (mut frames, rate) = frames(track, codec, limits)?;
    let (skip, unheard) = delays(source, &mkv, track, (codec, rate), limits)?;
    let scale = mkv.info.timestamp_scale;
    let from = match (seek.cluster, seek.read_from_ns()) {
        (Some(at), _) => Some(at),
        (None, Some(ns)) => cluster_before(source, &mkv, number, ns / scale.max(1), limits)?,
        (None, None) => None,
    };
    frames.seek_dts(from.is_some());
    // Read from a cluster midway, the codec's delay is behind: the blocks' times place them.
    let trim = Trim::from_start(skip.saturating_sub(unheard), from.is_none());
    // Even where HE-AAC decodes at twice the rate the track gives, ffmpeg drops the codec delay
    // as samples at the track's rate (`docs/observations/m4a-gapless.md`).
    let mut sink = Sink::new(each, trim);
    seek.tell(&mut sink);
    sink.delayed(skip);
    let (skip, rate_f) = (skip as f64, f64::from(rate));
    let fixed = even(codec);
    let at_time = |timestamp: i64| timestamp as f64 * scale as f64 * rate_f / 1e9 - skip;
    // Frames start every frame's length from the track's first block, which needn't be the
    // timeline's 0 (sound that starts after the picture): the grid is anchored there, at the
    // nearest sample to its time, where decoding from the start puts it.
    // A Vorbis stream's first packet decodes to nothing: its sound starts with the second.
    let silent = usize::from(*codec == Codec::Vorbis);
    let first_time = if fixed || seek.times() {
        block_time(source, &mkv, (number, silent), limits)?
    } else {
        None
    };
    let grid = first_time.filter(|_| fixed).map(|t| at_time(t).round());
    let time = |timestamp: i64| {
        let ticks = timestamp.saturating_sub(first_time?);
        Some(Time {
            seconds: ticks as f64 * scale as f64 / 1e9,
            within: scale as f64 / 1e9,
            fixed,
        })
    };
    let placed = |timestamp: i64| Placed {
        at: at_time(timestamp),
        within: scale as f64 * rate_f / 1e9,
        frames_from: grid,
    };
    let mut tally = Tally::default();
    if let Some(config) = frames.alac_config().filter(|_| threads.get() > 1) {
        let read = |feed: &mut crate::alac::Read<'_>| {
            let mut first = true;
            pieria_mkv::each_frame(source, &mkv, &[number], from, limits, |frame| {
                let padding = frame.discard_padding.and_then(|ns| u64::try_from(ns).ok());
                let cut = padding.map_or(0, |ns| samples_in(ns, rate));
                // As below: from the start only the first block's time counts.
                let place = (frame.lace.index == 0 && (from.is_some() || first))
                    .then(|| placed(frame.timestamp));
                first = first && place.is_none();
                Ok(if feed(frame.data, cut, place) {
                    ControlFlow::Continue(())
                } else {
                    ControlFlow::Break(())
                })
            })
        };
        crate::alac::decode(config, limits, threads, &mut sink, &mut tally, read)?;
        tally.verdict()?;
        return Ok(sink.samples);
    }
    let mut first = true;
    pieria_mkv::each_frame(source, &mkv, &[number], from, limits, |frame| {
        // From the start, counting is exact and the first block's time says where the stream
        // starts; after a seek, every block's time narrows down where they sit.
        if frame.lace.index == 0 && (from.is_some() || first) {
            let mut place = placed(frame.timestamp);
            place.at += from.map_or(unheard as f64, |_| 0.0);
            sink.place(place);
            first = false;
        }
        sink.time(
            (frame.lace.index == 0)
                .then_some(frame.timestamp)
                .and_then(time),
        );
        // Padding at a block's start (a negative value) wasn't seen from any writer: only the
        // end's is dropped.
        let padding = frame.discard_padding.and_then(|ns| u64::try_from(ns).ok());
        sink.cut_next(padding.map_or(0, |ns| samples_in(ns, rate)), None);
        // Frames laced into a block share its timestamp: only the first one's says where it
        // starts, the rest follow on from it.
        if let Ok(ticks) = u64::try_from(frame.timestamp)
            && frame.lace.index == 0
        {
            frames.place(Place::Time(ticks.saturating_mul(mkv.info.timestamp_scale)));
        }
        // A hybrid WavPack block's correction (the codec mappings' BlockAddID 1), or none.
        let correction = frame.additions.into_iter().find(|m| m.id == 1);
        frames.correction(correction.map(|m| m.data).unwrap_or_default());
        let flow = frames.packet(&frame.data, &mut sink, &mut tally);
        sink.cut_next(0, None);
        pieria_core::buffers::give(frame.data);
        flow
    })?;
    tally.verdict()?;
    Ok(sink.samples)
}

/// Whether `codec`'s frames all hold as many samples.
fn even(codec: &Codec) -> bool {
    matches!(
        codec,
        Codec::Aac
            | Codec::Ac3
            | Codec::Eac3
            | Codec::Dts
            | Codec::TrueHd
            | Codec::Mp3
            | Codec::Mp2
            | Codec::Mp1
            | Codec::Opus
            // Their encoders and muxers keep to one length but for the last. Where one doesn't, a
            // block still sits within what its time allows.
            | Codec::Flac
            | Codec::Alac
            | Codec::WavPack
            | Codec::Pcm
    )
}

/// The decoder for `track`, and its sample rate as the track gives it.
fn frames(track: &Track, codec: &Codec, limits: &Limits) -> Result<(Frames, u32), Error> {
    let audio = track
        .audio
        .as_ref()
        .ok_or(unsupported("an audio track without its audio settings"))?;
    let rate = audio
        .output_sampling_frequency
        .unwrap_or(audio.sampling_frequency);
    // Rates are whole numbers of hertz; `as` saturates anything a file makes of them.
    let rate = rate.round() as u32;
    let frames = match codec {
        Codec::Flac => {
            let info = pieria_headers::flac::parse_header(&track.codec_private)?;
            let order = speakers::xiph(info.channels);
            Frames::Flac(pieria_flac::FrameDecoder::new(Some(info), *limits), order)
        }
        Codec::Pcm => {
            let bits = audio.bit_depth.unwrap_or(0);
            let encoding = pieria_pcm::tracks::matroska(&track.codec_id, bits)
                .ok_or(unsupported("a Matroska PCM encoding Pieria doesn't read"))?;
            let channels = u8::try_from(audio.channels)
                .ok()
                .filter(|&c| c > 0)
                .ok_or(unsupported("a PCM track's channel count"))?;
            let decoder = pieria_pcm::Decoder::new(encoding, channels, rate, *limits);
            Frames::Pcm(decoder, speakers::unknown(channels))
        }
        Codec::Ac3 | Codec::Eac3 => Frames::ac3(),
        Codec::Vorbis => {
            let decoder = pieria_vorbis::Decoder::from_codec_private(&track.codec_private, limits)?;
            let order = speakers::vorbis(decoder.identification().channels);
            Frames::Vorbis(Box::new(decoder), order)
        }
        Codec::Dts => Frames::dts(),
        Codec::TrueHd => Frames::truehd(),
        Codec::Mp3 | Codec::Mp2 | Codec::Mp1 => Frames::mp3(),
        // Opus decodes at 48 kHz, whatever rate the track gives.
        Codec::Opus => {
            let config = parse_opus_head(&track.codec_private)?;
            return Ok((Frames::opus(&config)?, pieria_opus::SAMPLE_RATE));
        }
        Codec::Aac => Frames::aac(&track.codec_private)?,
        // ffmpeg's LATM in `A_MS/ACM`: LOAS frames, and the AudioSpecificConfig after the
        // WAVEFORMATEX, if any, for the frames before the first config.
        Codec::AacLatm => {
            let config = latm::wave_format_config(&track.codec_private)
                .and_then(|c| pieria_headers::aac::parse_audio_specific_config(c).ok());
            Frames::latm(config.map(latm::StreamMuxConfig::from_audio))
        }
        Codec::Alac => Frames::alac(pieria_alac::Config::parse(&track.codec_private)?, limits),
        Codec::WavPack => Frames::wavpack(&track.codec_private, limits),
        _ => return Err(unsupported("a codec Pieria doesn't decode")),
    };
    Ok((frames, rate))
}

/// Where the last cluster that a cue puts at or before `ticks` starts in the file, if the cue
/// holds: it names a cluster (its ID there, from the first cluster on, before the file's end)
/// whose first block of track `number` comes no later than `ticks`. `None` where no cue does, the
/// file has none, or the cue doesn't hold, so the stream is decoded from its start.
fn cluster_before<S: Source + ?Sized>(
    source: &S,
    mkv: &pieria_mkv::Matroska,
    number: u64,
    ticks: u64,
    limits: &Limits,
) -> Result<Option<u64>, Error> {
    let cues = pieria_mkv::read_cues(source, mkv, limits)?;
    let Some(at) = cues
        .iter()
        .filter(|c| c.time <= ticks)
        .max_by_key(|c| (c.time, c.cluster_at))
        .map(|c| c.cluster_at)
    else {
        return Ok(None);
    };
    let mut id = [0u8; 4];
    if pieria_core::read_exact_at(source, at, &mut id).is_err() || id != CLUSTER_ID {
        return Ok(None);
    }
    let mut first = None;
    let walked = pieria_mkv::each_frame(source, mkv, &[number], Some(at), limits, |frame| {
        first = Some(frame.timestamp);
        Ok(ControlFlow::Break(()))
    });
    Ok(match (walked, first) {
        (Ok(()), Some(t)) if u64::try_from(t).is_ok_and(|t| t <= ticks) => Some(at),
        _ => None,
    })
}

/// The time of track `number`'s first frame after `skipped` others, in the segment's ticks; `None`
/// for a track without one.
fn block_time<S: Source + ?Sized>(
    source: &S,
    mkv: &pieria_mkv::Matroska,
    (number, skipped): (u64, usize),
    limits: &Limits,
) -> Result<Option<i64>, Error> {
    let (mut seen, mut time) = (0, None);
    pieria_mkv::each_frame(source, mkv, &[number], None, limits, |frame| {
        seen += 1;
        Ok(if seen > skipped {
            time = Some(frame.timestamp);
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        })
    })?;
    Ok(time)
}

/// The codec's delay in samples, and how many of them never come out of the decoder: a Vorbis
/// stream's first packet decodes to nothing but takes its time, so the sound starts that much
/// later, and a codec delay counts it.
fn delays<S: Source + ?Sized>(
    source: &S,
    mkv: &pieria_mkv::Matroska,
    track: &Track,
    (codec, rate): (&Codec, u32),
    limits: &Limits,
) -> Result<(u64, u64), Error> {
    let delay = samples_in(track.codec_delay_ns, rate);
    if delay == 0 && *codec == Codec::Opus {
        let head = parse_opus_head(&track.codec_private)?;
        return Ok((u64::from(head.pre_skip), 0));
    }
    if *codec != Codec::Vorbis {
        return Ok((delay, 0));
    }
    let [identification, _, setup] = pieria_vorbis::split_xiph(&track.codec_private)?;
    let mut lengths = pieria_vorbis::PacketLengths::new(identification, setup, limits)?;
    let mut samples = None;
    pieria_mkv::each_frame(source, mkv, &[track.number], None, limits, |frame| {
        samples = lengths.count(&frame.data);
        Ok(ControlFlow::Break(()))
    })?;
    Ok((delay, samples.map_or(0, u64::from)))
}

/// A Cluster element's ID (Matroska, RFC 9559).
const CLUSTER_ID: [u8; 4] = [0x1F, 0x43, 0xB6, 0x75];

/// The whole samples at `rate` nearest to `ns` nanoseconds.
pub(crate) fn samples_in(ns: u64, rate: u32) -> u64 {
    let samples = (u128::from(ns) * u128::from(rate) + 500_000_000) / 1_000_000_000;
    u64::try_from(samples).unwrap_or(u64::MAX)
}
