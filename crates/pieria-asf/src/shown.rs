//! When a video stream's frames are shown. The file stores when each is decoded, and every frame
//! is shown at one of those times: H.264's and HEVC's in the order of their picture order counts,
//! as many frames after they're decoded as the stream reorders; MPEG-1, MPEG-2, MPEG-4 Part 2 and
//! VC-1 by each picture's type, a B-picture at its own time and any other at the time of the next
//! such one, where the stream may hold B-pictures; other codecs' as they're decoded. That is when
//! ffmpeg's decoders show them (`docs/observations/asf.md`).

use std::borrow::Cow;
use std::collections::VecDeque;
use std::ops::ControlFlow;

use pieria_avi::{BitmapInfo, FrameOrder, Unpacked, Unpacker, VideoCodec, video_codec};
use pieria_core::{Error, Limits, Source};
use pieria_headers::{config, h264, mpeg2, mpeg4, nal};

use crate::keyframes::time_of;
use crate::{Asf, Format, Frame, each_frame};

mod types;

use types::{Typed, Types};

/// The most frames read ahead to learn a stream's setup: its first keyframe, and how many frames
/// H.264 that doesn't say reorders.
const PROBED: usize = 64;

/// The most frames held for the times they're shown, far more than a stream reorders.
const MOST_HELD: usize = 64;

/// The most frames H.264 and HEVC reorder: as many as their decoded picture buffers hold.
const MOST_REORDERED: usize = 16;

/// How many times of frames past are kept, and how many more may come before they're dropped.
const TIMES_KEPT: usize = 256;

/// A frame with the time it's shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    /// The frame. Its time is when it's decoded.
    pub frame: Frame,
    /// When it's shown, in milliseconds from the file's start.
    pub time: i64,
    /// The time the file stores it with: the frame's own, but for one of several packed together.
    pub stored: i64,
}

/// Where a frame packed with others was stored.
#[derive(Debug, Clone, Copy)]
struct Origin {
    time: i64,
    offset: u64,
    stream: usize,
    /// Whether it's the first of a stored frame the file marks as a keyframe.
    keyframe: bool,
}

/// Works out when a video stream's frames are shown, a frame at a time in decode order, from the
/// file's start or from a keyframe.
#[derive(Debug)]
pub struct ShownOrder {
    rule: Rule,
    setup: Vec<u8>,
    /// The size of the length before each NAL unit, where they don't follow start codes.
    lengths: Option<u8>,
    /// Takes MPEG-4 Part 2's packed frames apart.
    packed: Option<Unpacker>,
    /// The times of the last frames, the first of them of frame number `base`.
    times: Vec<i64>,
    base: usize,
    held: VecDeque<Held>,
    /// Where each frame that waits in `packed` was stored.
    origins: VecDeque<Origin>,
}

/// What tells when a frame is shown.
#[derive(Debug)]
enum Rule {
    /// Picture order counts, the first frame shown as many frames late as `delay` says.
    Counts { order: FrameOrder, delay: usize },
    /// Each picture's type.
    Types(Types),
    /// It's shown when it's decoded.
    Decoded,
}

/// A frame waiting for the time it's shown.
#[derive(Debug)]
struct Held {
    place: usize,
    /// The number of the frame at whose time it's shown.
    at: Option<usize>,
    stored: i64,
    frame: Frame,
}

impl ShownOrder {
    /// The order of the video stream `stream` (its place in [`Asf::streams`]), read from the
    /// file's start, or from a keyframe further on where `from_start` is false. The stream's first
    /// frames are read, for what its setup data leaves out.
    pub fn new<S: Source + ?Sized>(
        source: &S,
        asf: &Asf,
        stream: usize,
        from_start: bool,
        limits: &Limits,
    ) -> Result<Self, Error> {
        let Some(Format::Video(format)) = asf.streams.get(stream).map(|s| &s.format) else {
            return Err(Error::Invalid {
                at: 0,
                what: "a stream that isn't video, or that the file doesn't have",
            });
        };
        let first = first_keyframe(source, asf, stream, limits)?;
        let record = record(format);
        let lengths = record.as_ref().map(|r| r.nal_length_size);
        let extra = match &record {
            Some(r) => start_coded(r.sps.iter().chain(&r.pps).map(|unit| &**unit)).into(),
            None => Cow::from(&format.extra),
        };
        let both = [&extra[..], &annex_b(&first, lengths)].concat();
        let code = format.compression.map(|b| b.to_ascii_uppercase());
        let codec = video_codec(format.compression);
        let setup = match codec {
            VideoCodec::H264 | VideoCodec::Hevc => parameter_sets(codec, &both),
            VideoCodec::Mpeg4Part2 => mpeg4_headers(&extra, &first),
            _ => Vec::new(),
        };
        let rule = match (codec, &code) {
            (VideoCodec::H264 | VideoCodec::Hevc, _) => {
                let order = || FrameOrder::new(codec, &setup, *limits);
                match (order(), order()) {
                    (Some(order), Some(ahead)) => Rule::Counts {
                        delay: match reordered(codec, &setup, &order) {
                            Some(delay) => delay,
                            None => delay_seen(source, asf, stream, lengths, ahead, limits)?,
                        }
                        .min(MOST_REORDERED),
                        order,
                    },
                    _ => Rule::Decoded,
                }
            }
            (VideoCodec::Mpeg4Part2, _) => {
                let layer = mpeg4::find_layer(&setup);
                let low_delay = layer.is_none_or(|l| l.low_delay != Some(false));
                Rule::Types(Types::new(Typed::Mpeg4, !low_delay, false))
            }
            (VideoCodec::Mpeg2, _) | (_, b"MPG1") => {
                let sequence = mpeg2::find_sequence(&both).ok().flatten();
                let low_delay = sequence.is_some_and(|s| s.low_delay == Some(true));
                Rule::Types(Types::new(Typed::Mpeg2, !low_delay, from_start))
            }
            (_, b"WVC1" | b"WMV3") => {
                let types = types::vc1(&code == b"WVC1", format, &both);
                types.map_or(Rule::Decoded, Rule::Types)
            }
            _ => Rule::Decoded,
        };
        Ok(Self {
            rule,
            packed: (codec == VideoCodec::Mpeg4Part2).then(|| Unpacker::new(&setup)),
            setup,
            lengths,
            times: Vec::new(),
            base: 0,
            held: VecDeque::new(),
            origins: VecDeque::new(),
        })
    }

    /// What a decoder is handed before the first frame, from the stream's setup data and its first
    /// keyframe: H.264's and HEVC's parameter sets after start codes, or MPEG-4 Part 2's headers.
    /// None for other codecs.
    pub fn setup(&self) -> &[u8] {
        &self.setup
    }

    /// The NAL units of `data`, a frame of H.264 or HEVC.
    pub fn units<'a>(&self, data: &'a [u8]) -> Vec<&'a [u8]> {
        match self.lengths {
            Some(size) => nal::length_prefixed(data, size).unwrap_or_default(),
            None => nal::annex_b(data),
        }
    }

    /// Takes the next frame in decode order, and gives the frames whose times are now known, in
    /// decode order too.
    pub fn push(&mut self, frame: Frame) -> Vec<Shown> {
        self.make_places(&frame);
        let place = self.next();
        self.times.push(frame.time);
        match &mut self.packed {
            None => self.hold(place, frame.time, frame),
            Some(packed) => {
                let origin = Origin {
                    time: frame.time,
                    offset: frame.offset,
                    stream: frame.stream,
                    keyframe: frame.keyframe,
                };
                let before = packed.waiting();
                let parts = packed.take(place as u64, frame.data, frame.keyframe);
                let taken = parts.len().saturating_add(packed.waiting());
                let rest = Origin {
                    keyframe: false,
                    ..origin
                };
                let all = std::iter::once(origin).chain(std::iter::repeat(rest));
                self.origins.extend(all.take(taken.saturating_sub(before)));
                self.unpacked(parts);
            }
        }
        let out = self.ready(false);
        if self.times.len() > 2 * TIMES_KEPT {
            self.times.drain(..TIMES_KEPT);
            self.base = self.base.saturating_add(TIMES_KEPT);
        }
        out
    }

    /// Where packed B-frames still wait for frames that stand in for them, and `frame` is already
    /// the next picture that isn't a B-frame, those were left out of the file, as ffmpeg leaves out
    /// empty ones: puts their times evenly before `frame`'s.
    fn make_places(&mut self, frame: &Frame) {
        let packed = self.packed.as_ref();
        let left_out = packed
            .filter(|p| !p.stands_in(&frame.data) && !Typed::Mpeg4.is_b(&frame.data))
            .map_or(0, Unpacker::waiting);
        let Some(&last) = self.times.last() else {
            return;
        };
        let parts = i64::try_from(left_out)
            .unwrap_or(i64::MAX)
            .saturating_add(1);
        let gap = frame.time.saturating_sub(last) / parts;
        for n in 1..parts {
            self.times.push(last.saturating_add(gap.saturating_mul(n)));
        }
    }

    /// Holds the frames `parts`, taken out of stored ones.
    fn unpacked(&mut self, parts: Vec<Unpacked>) {
        for part in parts {
            let Some(origin) = self.origins.pop_front() else {
                return;
            };
            let place = usize::try_from(part.decode).unwrap_or(usize::MAX);
            let frame = Frame {
                stream: origin.stream,
                time: self.time(place).unwrap_or(origin.time),
                keyframe: origin.keyframe,
                offset: origin.offset,
                data: part.data,
            };
            self.hold(place, origin.time, frame);
        }
    }

    /// The frames still held, at the stream's end.
    pub fn finish(&mut self) -> Vec<Shown> {
        let parts = self.packed.as_mut().map(Unpacker::finish);
        self.unpacked(parts.unwrap_or_default());
        let last = self.held.back().map_or(0, |h| h.place.saturating_add(1));
        let next = self.next().max(last);
        let known = match &mut self.rule {
            Rule::Counts { order, delay } => places(order.finish(), *delay),
            Rule::Types(types) => types.finish(next).into_iter().collect(),
            Rule::Decoded => Vec::new(),
        };
        self.place(&known);
        self.ready(true)
    }

    /// The number of the next frame.
    fn next(&self) -> usize {
        self.base.saturating_add(self.times.len())
    }

    /// The time of frame number `n`, one past the last going on at its pace.
    fn time(&self, n: usize) -> Option<i64> {
        time_of(&self.times, n.checked_sub(self.base)?)
    }

    fn hold(&mut self, place: usize, stored: i64, frame: Frame) {
        let known = match &mut self.rule {
            Rule::Counts { order, delay } => {
                let data = annex_b(&frame.data, self.lengths);
                places(order.push(place as u64, &data), *delay)
            }
            Rule::Types(types) => types.push(place, &frame.data),
            Rule::Decoded => vec![(place, place)],
        };
        self.held.push_back(Held {
            place,
            at: None,
            stored,
            frame,
        });
        self.place(&known);
    }

    /// Notes at which frame's time each of `known` is shown.
    fn place(&mut self, known: &[(usize, usize)]) {
        for &(place, at) in known {
            if let Some(held) = self.held.iter_mut().find(|h| h.place == place) {
                held.at = Some(at);
            }
        }
    }

    /// Takes out the frames whose times are known, or, at the stream's `end`, all. One waiting
    /// longer than any stream reorders is shown when it's decoded.
    fn ready(&mut self, end: bool) -> Vec<Shown> {
        let mut out = Vec::new();
        while let Some(first) = self.held.front() {
            let given_up = end || self.held.len() > MOST_HELD;
            let at = match first.at {
                Some(at) if at < self.next() || given_up => Some(at),
                None if given_up => None,
                _ => break,
            };
            let time = at.and_then(|at| self.time(at));
            if let Some(Held { frame, stored, .. }) = self.held.pop_front() {
                let time = time.unwrap_or(frame.time);
                out.push(Shown {
                    frame,
                    time,
                    stored,
                });
            }
        }
        out
    }
}

/// The configuration record an H.264 stream copied from MP4 keeps as its setup data, its NAL
/// units after lengths. It starts with its version, 1; start codes start with a 0.
fn record(format: &BitmapInfo) -> Option<config::AvcConfig> {
    let h264 = video_codec(format.compression) == VideoCodec::H264;
    let record = h264 && format.extra.first() == Some(&1);
    config::parse_avc_config(&format.extra)
        .ok()
        .filter(|_| record)
}

/// The data of the stream's first keyframe, or of its first frame where none of the first
/// [`PROBED`] is one.
fn first_keyframe<S: Source + ?Sized>(
    source: &S,
    asf: &Asf,
    stream: usize,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    let mut first = Vec::new();
    let mut read = 0;
    each_frame(source, asf, &[stream], 0, limits, |frame| {
        read += 1;
        if frame.keyframe || read == 1 {
            first = frame.data;
        }
        Ok(if frame.keyframe || read == PROBED {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        })
    })?;
    Ok(first)
}

/// How many frames an H.264 or HEVC stream says it reorders, by `setup`, its parameter sets.
fn reordered(codec: VideoCodec, setup: &[u8], order: &FrameOrder) -> Option<usize> {
    if codec == VideoCodec::Hevc {
        return Some(order.window());
    }
    let units = nal::annex_b(setup);
    let mut sets = units.iter().filter(|u| is_parameter_set(codec, u));
    let sps = sets.find_map(|u| h264::parse_sps(u).ok())?;
    usize::try_from(sps.max_num_reorder_frames?).ok()
}

/// How many frames an H.264 stream reorders by its first frames, ordered by `order`: the most that
/// one of them is shown ahead of its place.
fn delay_seen<S: Source + ?Sized>(
    source: &S,
    asf: &Asf,
    stream: usize,
    lengths: Option<u8>,
    mut order: FrameOrder,
    limits: &Limits,
) -> Result<usize, Error> {
    let mut known = Vec::new();
    let mut read = 0;
    each_frame(source, asf, &[stream], 0, limits, |frame| {
        known.extend(order.push(read, &annex_b(&frame.data, lengths)));
        read += 1;
        Ok(if read == PROBED as u64 {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        })
    })?;
    known.extend(order.finish());
    let ahead = known.iter().map(|(place, at)| place.saturating_sub(*at));
    Ok(ahead
        .max()
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or(0))
}

/// The frame numbers `known` gives, each shown `delay` frames after its place in the order shown.
fn places(known: Vec<(u64, u64)>, delay: usize) -> Vec<(usize, usize)> {
    let number = |n: u64| usize::try_from(n).unwrap_or(usize::MAX);
    let known = known.into_iter();
    known
        .map(|(place, at)| (number(place), number(at).saturating_add(delay)))
        .collect()
}

/// Whether the NAL unit `unit` is a parameter set: H.264's types 7, 8, 13 and 15 (table 7-1), and
/// HEVC's 32 to 34 (table 7-1).
fn is_parameter_set(codec: VideoCodec, unit: &[u8]) -> bool {
    unit.first().is_some_and(|&header| match codec {
        VideoCodec::Hevc => matches!(header >> 1 & 0x3F, 32..=34),
        _ => matches!(header & 0x1F, 7 | 8 | 13 | 15),
    })
}

/// The parameter sets in `data`, after start codes, none twice.
fn parameter_sets(codec: VideoCodec, data: &[u8]) -> Vec<u8> {
    let mut sets: Vec<&[u8]> = Vec::new();
    for unit in nal::annex_b(data) {
        if is_parameter_set(codec, unit) && !sets.contains(&unit) {
            sets.push(unit);
        }
    }
    start_coded(sets.into_iter())
}

/// MPEG-4 Part 2's headers: the setup data `extra`, or, where that holds no layer's, those before
/// the picture of the first keyframe.
fn mpeg4_headers(extra: &[u8], first: &[u8]) -> Vec<u8> {
    if mpeg4::find_layer(extra).is_some() {
        return extra.to_vec();
    }
    let end = mpeg4::pictures(first).next().map_or(0, |(at, _)| at);
    first.get(..end).unwrap_or_default().to_vec()
}

/// `data` with its NAL units after start codes: as it is, or taken from after their `lengths`.
fn annex_b(data: &[u8], lengths: Option<u8>) -> Cow<'_, [u8]> {
    match lengths {
        Some(size) => {
            let units = nal::length_prefixed(data, size).unwrap_or_default();
            start_coded(units.into_iter()).into()
        }
        None => data.into(),
    }
}

fn start_coded<'a>(units: impl Iterator<Item = &'a [u8]>) -> Vec<u8> {
    let mut out = Vec::new();
    for unit in units {
        out.extend_from_slice(&[0, 0, 1]);
        out.extend_from_slice(unit);
    }
    out
}

#[cfg(test)]
mod tests;
