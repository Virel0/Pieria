//! Short M2TS sources can be checked in full within one host budget. Make a lossless
//! conversion to the existing writer's sample format. Index and cut use the same checks.

mod clock;
use clock::Clock;
mod hevc;
mod schedule;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Avc,
    Hevc,
}

enum Config {
    Avc(Box<Avc>),
    Hevc(Box<hevc::Config>),
}

impl Config {
    fn new(mode: Mode, data: &[u8], limits: &Limits) -> Result<Self, Error> {
        match mode {
            Mode::Avc => Ok(Self::Avc(Box::new(Avc::new(data, limits)?))),
            Mode::Hevc => Ok(Self::Hevc(Box::new(hevc::Config::new(data, limits)?))),
        }
    }

    fn picture(&self, data: &[u8], limits: &Limits) -> Result<(bool, Vec<u8>), Error> {
        match self {
            Self::Avc(c) => c.picture(data, limits),
            Self::Hevc(c) => c.picture(data, limits),
        }
    }
}

pub(super) use schedule::{init, schedule, window};

use pieria_core::{Error, Limits, Source, read_exact_at};
use pieria_headers::{aac, h264, nal};
use pieria_probe::{AudioProfile, Chroma, Codec, Details, Keyframe, KeyframeList};
use pieria_ts::{Frame, Payload, StreamSetup, Writer};

fn unsupported() -> Error {
    Error::Unsupported {
        at: 0,
        what: "an unsupported M2TS cut",
    }
}

fn ns(ticks: i64) -> i64 {
    ticks * 100_000 / 9
}

struct Sample {
    stream: usize,
    pts: i64,
    dts: i64,
    keyframe: bool,
    data: Vec<u8>,
}

pub(super) struct Clip {
    pub(super) index: KeyframeList,
    samples: Vec<Sample>,
    record: Vec<u8>,
    channels: u8,
}

impl Clip {
    pub(super) fn read(source: &impl Source, limits: &Limits) -> Result<Self, Error> {
        let size = source
            .size()
            .filter(|&n| n > 0 && n <= 12 * 1024 * 1024 && n.is_multiple_of(192))
            .ok_or_else(unsupported)?;
        let mut bytes = vec![0; usize::try_from(size).map_err(|_| unsupported())?];
        read_exact_at(source, 0, &mut bytes)?;
        let [video, audio] = pieria_ts::avc_clip(&bytes, limits)?;
        let report = pieria_probe::probe(&bytes, limits)?;
        let (pic, clock, channels) =
            format(&report, video.first().ok_or_else(unsupported)?, Mode::Avc)?;
        let origin = pts(video.first().ok_or_else(unsupported)?)?
            .min(pts(audio.first().ok_or_else(unsupported)?)?);
        let config = Config::new(
            Mode::Avc,
            &video.first().ok_or_else(unsupported)?.data,
            limits,
        )?;
        let (mut samples, keyframes) = pictures(video, origin, clock, limits, &config)?;
        let Config::Avc(avc) = config else {
            return Err(unsupported());
        };
        let record = avc.record;
        let end =
            clock.presentation(i64::try_from(samples.len()).map_err(|_| unsupported())?) - origin;
        if report
            .duration_ns
            .is_none_or(|d| d.abs_diff(ns(end).unsigned_abs()) > 25_000_000)
        {
            return Err(unsupported());
        }
        soundtrack(&mut samples, audio, origin, 0, end, true, channels)?;
        samples.sort_by_key(|s| s.dts);
        Ok(Self {
            index: KeyframeList {
                schema: pieria_probe::SCHEMA,
                stream: 0,
                start_ns: Some(0),
                frame_rate: pic.frame_rate,
                reorder_frames: pic.reorder_frames,
                keyframes,
            },
            samples,
            record,
            channels,
        })
    }

    pub(super) fn segment(self, start: Option<i64>, end: Option<i64>) -> Result<Vec<u8>, Error> {
        let boundary = |value| {
            self.index
                .keyframes
                .iter()
                .skip(1)
                .any(|k| k.pts_ns == value)
        };
        if start.is_some_and(|v| !boundary(v))
            || end.is_some_and(|v| !boundary(v))
            || start.zip(end).is_some_and(|(a, b)| a >= b)
        {
            return Err(unsupported());
        }
        emit(self.samples, self.record, self.channels, start, end)
    }
}

fn emit(
    samples: Vec<Sample>,
    record: Vec<u8>,
    channels: u8,
    start: Option<i64>,
    end: Option<i64>,
) -> Result<Vec<u8>, Error> {
    let mut writer = Writer::new(&[
        StreamSetup {
            pid: 256,
            codec: pieria_ts::Codec::H264 { record },
            language: None,
        },
        StreamSetup {
            pid: 257,
            codec: pieria_ts::Codec::Aac {
                // AAC LC at 48 kHz. The supported channel counts equal
                // their ADTS channel configuration.
                config: vec![0x11, 0x80 | (channels << 3)],
            },
            language: None,
        },
    ])?;
    let mut out = vec![];
    writer.start_chunk(&mut out);
    let (mut picture, mut sound) = (false, false);
    for sample in samples {
        let time = ns(sample.pts);
        if start.is_some_and(|a| time < a) || end.is_some_and(|b| time >= b) {
            continue;
        }
        if sample.stream == 0 {
            if !picture && !sample.keyframe {
                return Err(unsupported());
            }
            picture = true;
        } else {
            sound = true;
        }
        writer.write_frame(
            &Frame {
                stream: sample.stream,
                pts: sample.pts,
                dts: sample.dts,
                keyframe: sample.keyframe,
                data: &sample.data,
            },
            &mut out,
        )?;
        if out.len() > 16 * 1024 * 1024 {
            return Err(unsupported());
        }
    }
    writer.end_chunk(&mut out);
    if !picture || !sound || out.len() > 16 * 1024 * 1024 {
        return Err(unsupported());
    }
    Ok(out)
}
fn pts(p: &Payload) -> Result<i64, Error> {
    p.pts
        .and_then(|t| t.try_into().ok())
        .ok_or_else(unsupported)
}

fn adts_frame(data: &[u8], channels: u8) -> Result<(&[u8], &[u8]), Error> {
    let header = aac::parse_adts(data)?;
    if header.object_type != 2
        || header.sample_rate != 48000
        || header.channel_configuration != channels
        || header.raw_blocks != 1
        || header.frame_length <= 7
    {
        return Err(unsupported());
    }
    let (frame, rest) = data
        .split_at_checked(header.frame_length)
        .ok_or_else(unsupported)?;
    Ok((frame, rest))
}

// One PES may contain several complete ADTS frames. Assign a frame to exactly
// one cut by its first sample even when a cut lands in the middle of the PES.
fn soundtrack(
    samples: &mut Vec<Sample>,
    audio: Vec<Payload>,
    origin: i64,
    start: i64,
    end: i64,
    last: bool,
    channels: u8,
) -> Result<(), Error> {
    let mut time = pts(audio.first().ok_or_else(unsupported)?)? - origin;
    if time < 0 || time > start + 1920 {
        return Err(unsupported());
    }
    for p in audio {
        if pts(&p)? - origin != time || p.dts.is_some() || p.data.is_empty() {
            return Err(unsupported());
        }
        let mut data = p.data.as_slice();
        while !data.is_empty() {
            let (frame, rest) = adts_frame(data, channels)?;
            if samples.len() >= 32768 {
                return Err(unsupported());
            }
            samples.push(Sample {
                stream: 1,
                pts: time,
                dts: time,
                keyframe: true,
                data: frame.get(7..).ok_or_else(unsupported)?.to_vec(),
            });
            data = rest;
            time += 1920;
        }
    }
    if (last && time.abs_diff(end) > 1920) || (!last && time < end) {
        return Err(unsupported());
    }
    Ok(())
}

type Pictures = (Vec<Sample>, Vec<Keyframe>);

fn pictures(
    video: Vec<Payload>,
    origin: i64,
    clock: Clock,
    limits: &Limits,
    config: &Config,
) -> Result<Pictures, Error> {
    let first = video.first().ok_or_else(unsupported)?;
    let base = clock.slot(pts(first)?)?;
    if !(0..=1920).contains(&(pts(first)? - origin)) {
        return Err(unsupported());
    }

    let mut samples = vec![];
    let mut keys = vec![];
    let mut seen = vec![false; video.len()];
    let mut group = 0;
    for (n, p) in video.into_iter().enumerate() {
        let pts = pts(&p)? - origin;
        let dts = p
            .dts
            .and_then(|v| i64::try_from(v).ok())
            .map_or(pts, |v| v - origin);
        let pos = base + i64::try_from(n).map_err(|_| unsupported())?;
        if dts != clock.decode(pos) - origin
            || !(0..=clock.span()).contains(&(pts - dts))
            || pts < group
        {
            return Err(unsupported());
        }
        let slot = usize::try_from(clock.slot(pts + origin)? - base).map_err(|_| unsupported())?;
        if std::mem::replace(seen.get_mut(slot).ok_or_else(unsupported)?, true) {
            return Err(unsupported());
        }
        let (keyframe, data) = config.picture(&p.data, limits)?;
        if keyframe {
            // A leading B picture or a previous group's trailing picture would
            // leave a gap when the host requests this cut on its own.
            if slot != n
                || samples.iter().rev().take(16).any(|s: &Sample| s.pts >= pts)
                || keys.len() >= 3000
            {
                return Err(unsupported());
            }
            group = pts;
            keys.push(Keyframe {
                pts_ns: ns(pts),
                dts_ns: Some(ns(dts)),
            });
        } else if n == 0 {
            return Err(unsupported());
        }
        samples.push(Sample {
            stream: 0,
            pts,
            dts,
            keyframe,
            data,
        });
    }
    Ok((samples, keys))
}

struct Avc {
    sps: h264::Sps,
    pps: h264::Pps,
    sequence: Vec<u8>,
    picture: Vec<u8>,
    record: Vec<u8>,
}

impl Avc {
    fn new(data: &[u8], limits: &Limits) -> Result<Self, Error> {
        let units = nal::annex_b(data);
        let [_, sequence, picture, ..] = units.as_slice() else {
            return Err(unsupported());
        };
        let sps = h264::parse_sequence(sequence, limits)?;
        let pps = h264::parse_picture(picture, &sps, limits)?;
        if !sps.frame_mbs_only
            || pps.slice_groups.is_some()
            || pps.seq_parameter_set_id != sps.seq_parameter_set_id
            || sequence.len() + picture.len() > 1024
        {
            return Err(unsupported());
        }
        let [_, profile, flags, level] = *sequence.first_chunk().ok_or_else(unsupported)?;
        let mut record = vec![1, profile, flags, level, 255, 225];
        for unit in [sequence, picture] {
            let len = u16::try_from(unit.len()).map_err(|_| unsupported())?;
            record.extend_from_slice(&len.to_be_bytes());
            record.extend_from_slice(unit);
            if unit == sequence {
                record.push(1);
            }
        }
        Ok(Self {
            sps,
            pps,
            sequence: sequence.to_vec(),
            picture: picture.to_vec(),
            record,
        })
    }

    fn picture(&self, data: &[u8], limits: &Limits) -> Result<(bool, Vec<u8>), Error> {
        if !data.starts_with(&[0, 0, 0, 1, 9]) {
            return Err(unsupported());
        }
        let units = nal::annex_b(data);
        let [aud, body @ .., slice] = units.as_slice() else {
            return Err(unsupported());
        };
        if aud.len() != 2 {
            return Err(unsupported());
        }
        let header = h264::parse_slice_header(slice, &self.sps, &self.pps, limits)?;
        if header.first_mb_in_slice != 0
            || (header.idr
                && (header.kind() != h264::SliceKind::I
                    || slice.first().is_none_or(|v| v & 0x60 == 0)))
            || header.pic_parameter_set_id != self.pps.pic_parameter_set_id
        {
            return Err(unsupported());
        }
        let extra = if let [sps, pps, rest @ ..] = body
            && *sps == self.sequence
            && *pps == self.picture
        {
            rest
        } else {
            body
        };
        if extra.len() > 8 || extra.iter().any(|n| n.first() != Some(&6)) {
            return Err(unsupported());
        }
        let mut frame = vec![];
        for unit in extra.iter().chain(std::iter::once(slice)) {
            frame.extend_from_slice(
                &u32::try_from(unit.len())
                    .map_err(|_| unsupported())?
                    .to_be_bytes(),
            );
            frame.extend_from_slice(unit);
        }
        Ok((header.idr, frame))
    }
}

fn format<'a>(
    report: &'a pieria_probe::Report,
    first: &Payload,
    mode: Mode,
) -> Result<(&'a pieria_probe::Video, Clock, u8), Error> {
    let [v, a] = report.streams.as_slice() else {
        return Err(unsupported());
    };
    let (Details::Video(pic), Details::Audio(sound)) = (&v.details, &a.details) else {
        return Err(unsupported());
    };
    let accepted = match mode {
        Mode::Avc => v.codec == Codec::H264 && pic.hdr.is_none() && pic.bit_depth == Some(8),
        Mode::Hevc => v.codec == Codec::Hevc && hevc::accepts(pic),
    };
    if !accepted
        || a.codec != Codec::Aac
        || pic.dolby_vision.is_some()
        || pic.hdr10_plus
        || pic.chroma != Some(Chroma::Yuv420)
        || pic.interlaced != Some(false)
        || sound.profile != Some(AudioProfile::AacLc)
        || sound.sample_rate != Some(48000)
    {
        return Err(unsupported());
    }
    let clock = Clock::new(pic.frame_rate.ok_or_else(unsupported)?, first)?;
    let channels = match sound.channels {
        // ADTS values 1 through 6 each identify a single layout with
        // that many channels. Zero and 7 cannot use this mapping.
        Some(n @ 1..=6) => u8::try_from(n).map_err(|_| unsupported())?,
        _ => return Err(unsupported()),
    };
    Ok((pic, clock, channels))
}
