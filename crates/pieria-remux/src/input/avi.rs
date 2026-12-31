//! A remux's frames from an AVI file. AVI stores each stream's frames in decode order without
//! presentation times, so H.264's and HEVC's come from their picture order counts
//! ([`FrameOrder`]): a frame is shown at one of the stream's decode times, and decoded at the
//! presentation time the frames held back put it at, as for Matroska ([`DecodeTimes`]), so none
//! is shown before it's decoded. MPEG-4 Part 2's come from its frames' types in the same way, once
//! chunks that hold several are taken apart ([`Unpacker`]). Other video is shown when it's decoded.
//! Times are in each stream's ticks of `dwScale / dwRate` seconds, on a clock of `dwRate` ticks
//! a second.

use std::collections::VecDeque;
use std::ops::ControlFlow;

use pieria_avi::{
    Avi, Chunk, Format, FrameOrder, Index, Stream, Unpacked, Unpacker, VideoCodec, each_chunk,
    video_codec,
};
use pieria_core::{Error, Limits, Source};
use pieria_headers::{config, hevc, nal};

use super::transport::copy::length_prefixed;
use super::{Packet, Role, Start, Wanted};
use crate::budget::Budget;
use crate::{Clock, DecodeTimes};

/// NAL unit types (H.264, table 7-1): the parameter sets.
const SPS: u8 = 7;
const PPS: u8 = 8;

/// HEVC's NAL unit types (H.265, table 7-1): the parameter sets.
const HEVC_VPS: u8 = 32;
const HEVC_SPS: u8 = 33;
const HEVC_PPS: u8 = 34;

/// The stream with ID `id`: its place among the file's streams.
pub(crate) fn stream(avi: &Avi, id: u64) -> Result<&Stream, Error> {
    usize::try_from(id)
        .ok()
        .and_then(|i| avi.streams.get(i))
        .ok_or(unsupported("a stream the file doesn't have"))
}

/// The clock of stream `id`: `dwRate` ticks a second, a sample lasting `dwScale`.
pub(crate) fn clock(avi: &Avi, id: u64) -> Result<Clock, Error> {
    let s = stream(avi, id)?;
    if s.rate == 0 || s.scale == 0 {
        return Err(unsupported("a stream without its rate"));
    }
    Ok(Clock { timescale: s.rate })
}

/// The video codec of `s`, if it's video.
fn codec(s: &Stream) -> Option<VideoCodec> {
    match &s.format {
        Format::Video(b) => Some(video_codec(b.compression)),
        _ => None,
    }
}

/// The NAL unit type of a unit of `codec` whose first byte is `first`.
fn unit_type(codec: VideoCodec, first: u8) -> u8 {
    match codec {
        VideoCodec::Hevc => (first >> 1) & 0x3F,
        _ => first & 0x1F,
    }
}

/// H.264 or HEVC stream `id`'s parameter sets, as Annex B data, or MPEG-4 Part 2's headers: its
/// setup data's, else its first keyframe's, as [`pieria_avi::parameter_sets`] gives them to the keyframes listed too.
pub(crate) fn parameter_sets<S: Source + ?Sized>(
    source: &S,
    avi: &Avi,
    index: &Index,
    id: u64,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    let s = stream(avi, id)?;
    if !matches!(s.format, Format::Video(_)) {
        return Err(unsupported("copying a stream that isn't video as video"));
    }
    let place = usize::try_from(id).map_err(|_| unsupported("a stream ID out of range"))?;
    pieria_avi::parameter_sets(source, avi, index, place, limits)
}

/// The first unit of each type in `kinds` among the Annex B data `sets` of `codec`.
fn first_units(codec: VideoCodec, sets: &[u8], kinds: &[u8]) -> Result<Vec<Vec<u8>>, Error> {
    let units = nal::annex_b(sets);
    kinds
        .iter()
        .map(|&kind| {
            units
                .iter()
                .find(|u| u.first().is_some_and(|&h| unit_type(codec, h) == kind))
                .map(|u| u.to_vec())
                .ok_or(unsupported("video without its parameter sets"))
        })
        .collect()
}

/// H.264 stream `id`'s configuration record, for samples of 4-byte lengths.
pub(crate) fn avc_config<S: Source + ?Sized>(
    source: &S,
    avi: &Avi,
    index: &Index,
    id: u64,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    avc_record(&parameter_sets(source, avi, index, id, limits)?)
}

/// An H.264 configuration record from the first parameter sets among the Annex B data `sets`.
pub(super) fn avc_record(sets: &[u8]) -> Result<Vec<u8>, Error> {
    let units = first_units(VideoCodec::H264, sets, &[SPS, PPS])?;
    let [sps, pps] = units.as_slice() else {
        return Err(unsupported("H.264 without its parameter sets"));
    };
    config::write_avc_config(sps, pps)
}

/// HEVC stream `id`'s configuration record, for samples of 4-byte lengths, from its setup data
/// or first keyframe's parameter sets ([`hevc_record`]).
pub(crate) fn hevc_config<S: Source + ?Sized>(
    source: &S,
    avi: &Avi,
    index: &Index,
    id: u64,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    hevc_record(&parameter_sets(source, avi, index, id, limits)?, limits)
}

/// An HEVC configuration record from the first picture parameter set among the Annex B data
/// `sets`, the sequence parameter set it names, and the video parameter set that one names.
pub(super) fn hevc_record(sets: &[u8], limits: &Limits) -> Result<Vec<u8>, Error> {
    let units = nal::annex_b(sets);
    let of = |kind: u8| {
        units.iter().filter(move |u| {
            u.first()
                .is_some_and(|&h| unit_type(VideoCodec::Hevc, h) == kind)
        })
    };
    let missing = || unsupported("HEVC without its parameter sets");
    let pps = of(HEVC_PPS).next().ok_or_else(missing)?;
    let (_, sps_id) = hevc::picture_ids(pps)?;
    let sps = of(HEVC_SPS)
        .find(|u| hevc::sequence_id(u).ok() == Some(sps_id))
        .ok_or_else(missing)?;
    // `sps_video_parameter_set_id`: the first 4 bits after the header, which emulation
    // prevention can't reach.
    let vps_id = sps.get(2).map(|b| b >> 4);
    let vps = of(HEVC_VPS)
        .find(|u| hevc::video_id(u).ok() == vps_id)
        .ok_or_else(missing)?;
    config::write_hevc_config(vps, sps, pps, limits)
}

/// Where a copy starting at the video keyframe shown at `keyframe_pts` (in the clock's ticks)
/// starts: that keyframe's data. A keyframe the index doesn't list is refused.
pub(crate) fn start_at<S: Source + ?Sized>(
    source: &S,
    avi: &Avi,
    index: &Index,
    video: u64,
    keyframe_pts: i64,
    limits: &Limits,
) -> Result<Start, Error> {
    let scale = u64::from(stream(avi, video)?.scale);
    let place = usize::try_from(video).unwrap_or(usize::MAX);
    pieria_avi::keyframes(source, avi, index, place, limits)?
        .iter()
        .find(|k| i64::try_from(k.time.saturating_mul(scale)).ok() == Some(keyframe_pts))
        .map(|k| Start {
            at: k.offset,
            keyframe_pts,
        })
        .ok_or(Error::Invalid {
            at: 0,
            what: "a start time that isn't a keyframe in the file's index",
        })
}

/// A video frame read, waiting for its presentation time.
struct Waiting {
    decode: u64,
    pts: Option<u64>,
    keyframe: bool,
    data: Vec<u8>,
}

/// Where a copy from the keyframe `start` of the video stream `video` reads the audio stream
/// `audio` from: its first chunk shown at or after the keyframe, which a file may store before
/// the keyframe's own chunk. Its chunks from there on are all shown at or after it, as a
/// stream's times rise. Without one, the keyframe's chunk.
fn audio_from(avi: &Avi, index: &Index, audio: usize, video: usize, start: Start) -> u64 {
    let (Some(a), Some(v), Some(entries)) = (
        avi.streams.get(audio),
        avi.streams.get(video),
        index.streams.get(audio),
    ) else {
        return start.at;
    };
    // Shown at or after: time × scale_a / rate_a ≥ pts / rate_v, in whole numbers.
    let keyframe = i128::from(start.keyframe_pts) * i128::from(a.rate);
    let mut clock = pieria_avi::Timeline::new(a);
    entries
        .iter()
        .filter_map(|e| clock.place(e.size).map(|(t, _)| (e, t)))
        .find(|&(e, t)| {
            e.size > 0 && i128::from(t) * i128::from(a.scale) * i128::from(v.rate) >= keyframe
        })
        .map_or(start.at, |(e, _)| e.offset)
}

/// The most video frames held for their presentation times: far more than a stream may reorder
/// (16 frames), so only a frame whose time never comes, which can't happen, would reach it.
const MOST_HELD: usize = 64;

/// The video frames read and not yet handed on, in decode order.
struct Held {
    frames: VecDeque<Waiting>,
    /// Gives each frame, in decode order with its presentation time, a decode time no later
    /// than that, as for Matroska's video: a frame shown after a gap of dropped frames may be
    /// shown sooner after it's stored than the window says.
    times: DecodeTimes<(i64, Waiting)>,
    /// Ticks per frame.
    scale: i64,
    /// A copy from a keyframe: its presentation time, before which frames are left out.
    skip_before: Option<i64>,
}

impl Held {
    /// Holds a frame until its presentation time is known.
    fn wait(&mut self, decode: u64, keyframe: bool, data: Vec<u8>) {
        self.frames.push_back(Waiting {
            decode,
            pts: None,
            keyframe,
            data,
        });
    }

    /// Notes the presentation times `ready` gives, and hands on the frames from the first in
    /// decode order whose times are known, as soon as their decode times are.
    fn send(
        &mut self,
        ready: Vec<(u64, u64)>,
        each: &mut impl FnMut(Packet) -> Result<ControlFlow<()>, Error>,
    ) -> Result<ControlFlow<()>, Error> {
        for (decode, pts) in ready {
            if let Some(w) = self.frames.iter_mut().find(|w| w.decode == decode) {
                w.pts = Some(pts);
            }
        }
        while let Some(&Waiting { pts: Some(pts), .. }) = self.frames.front() {
            let Some(w) = self.frames.pop_front() else {
                break;
            };
            let pts = i64::try_from(pts)
                .unwrap_or(i64::MAX)
                .saturating_mul(self.scale);
            if self.skip_before.is_some_and(|k| pts < k) {
                pieria_core::buffers::give(w.data);
                continue;
            }
            let ready = self.times.push(pts, (pts, w));
            if self.hand_on(ready, each)?.is_break() {
                return Ok(ControlFlow::Break(()));
            }
        }
        if self.frames.len() > MOST_HELD {
            return Err(Error::Invalid {
                at: 0,
                what: "video frames whose presentation times never came",
            });
        }
        Ok(ControlFlow::Continue(()))
    }

    /// Hands on the frames still held, at the stream's end, after `rest` from the order.
    fn finish(
        &mut self,
        rest: Vec<(u64, u64)>,
        each: &mut impl FnMut(Packet) -> Result<ControlFlow<()>, Error>,
    ) -> Result<ControlFlow<()>, Error> {
        if self.send(rest, each)?.is_break() {
            return Ok(ControlFlow::Break(()));
        }
        let ready = self.times.finish();
        self.hand_on(ready, each)
    }

    fn hand_on(
        &self,
        ready: Vec<(i64, (i64, Waiting))>,
        each: &mut impl FnMut(Packet) -> Result<ControlFlow<()>, Error>,
    ) -> Result<ControlFlow<()>, Error> {
        for (dts, (pts, w)) in ready {
            let packet = Packet {
                role: Role::Video,
                pts,
                dts,
                duration: u64::try_from(self.scale).ok(),
                keyframe: w.keyframe,
                data: w.data,
            };
            if each(packet)?.is_break() {
                return Ok(ControlFlow::Break(()));
            }
        }
        Ok(ControlFlow::Continue(()))
    }
}

/// A video stream whose frames may be shown in another order than they're stored.
struct Ordered {
    order: FrameOrder,
    /// For MPEG-4 Part 2, what takes its chunks apart.
    packed: Option<Unpacker>,
}

impl Ordered {
    /// Holds the frames of the chunk `c`, and hands on those whose presentation times are known.
    fn take(
        &mut self,
        c: Chunk,
        held: &mut Held,
        each: &mut impl FnMut(Packet) -> Result<ControlFlow<()>, Error>,
    ) -> Result<ControlFlow<()>, Error> {
        let Some(packed) = &mut self.packed else {
            let ready = self.order.push(c.time, &c.data);
            held.wait(c.time, c.keyframe, length_prefixed(&nal::annex_b(&c.data)));
            pieria_core::buffers::give(c.data);
            return held.send(ready, each);
        };
        let frames = packed.take(c.time, c.data, c.keyframe);
        self.hold(frames, held, each)
    }

    /// The frames left to unpack at the stream's end, likewise.
    fn unpacked(
        &mut self,
        held: &mut Held,
        each: &mut impl FnMut(Packet) -> Result<ControlFlow<()>, Error>,
    ) -> Result<ControlFlow<()>, Error> {
        let frames = self.packed.as_mut().map(Unpacker::finish);
        self.hold(frames.unwrap_or_default(), held, each)
    }

    fn hold(
        &mut self,
        frames: Vec<Unpacked>,
        held: &mut Held,
        each: &mut impl FnMut(Packet) -> Result<ControlFlow<()>, Error>,
    ) -> Result<ControlFlow<()>, Error> {
        for f in frames {
            let ready = self.order.push(f.decode, &f.data);
            held.wait(f.decode, f.keyframe, f.data);
            if held.send(ready, each)?.is_break() {
                return Ok(ControlFlow::Break(()));
            }
        }
        Ok(ControlFlow::Continue(()))
    }
}

/// Calls `each` with every frame of `tracks`, from the file's start or from `start`, until the
/// file ends or `each` says to stop; H.264, HEVC and MPEG-4 Part 2 frames a few frames late, once their
/// presentation times are known, in decode order. A copy from a keyframe leaves out frames shown
/// before it, and takes the audio shown from the keyframe on, some of which may be stored before
/// it.
pub(super) fn each<S: Source + ?Sized>(
    source: &S,
    avi: &Avi,
    index: &Index,
    tracks: Wanted,
    start: Option<Start>,
    limits: &Limits,
    each: &mut impl FnMut(Packet) -> Result<ControlFlow<()>, Error>,
) -> Result<(), Error> {
    let place = |id: u64| usize::try_from(id).map_err(|_| unsupported("a stream ID out of range"));
    let video = tracks.video.map(place).transpose()?;
    let audio = tracks.audio.map(place).transpose()?;
    let scale = |n: Option<usize>| n.and_then(|n| avi.streams.get(n)).map_or(1, |s| s.scale);
    let audio_scale = u64::from(scale(audio));
    let mut order = match (tracks.video, video.and_then(|n| avi.streams.get(n))) {
        (Some(id), Some(s)) => match codec(s) {
            Some(c @ (VideoCodec::H264 | VideoCodec::Hevc | VideoCodec::Mpeg4Part2)) => {
                let sets = parameter_sets(source, avi, index, id, limits)?;
                let packed = (c == VideoCodec::Mpeg4Part2).then(|| Unpacker::new(&sets));
                FrameOrder::new(c, &sets, *limits).map(|order| Ordered { order, packed })
            }
            _ => None,
        },
        _ => None,
    };
    let window = order.as_ref().map_or(0, |o| o.order.window() as u32);
    let ticks = u64::from(scale(video));
    let mut held = Held {
        frames: VecDeque::new(),
        times: if start.is_some() {
            DecodeTimes::new(window, ticks, 1)
        } else {
            DecodeTimes::at_file_start(window, ticks, 1)
        },
        scale: i64::from(scale(video)),
        skip_before: start.map(|s| s.keyframe_pts),
    };
    let streams: Vec<usize> = video.into_iter().chain(audio).collect();
    let video_from = start.map_or(0, |s| s.at);
    let from = match (start, audio, video) {
        (Some(s), Some(a), Some(v)) => audio_from(avi, index, a, v, s).min(video_from),
        _ => video_from,
    };
    let mut stopped = false;
    // The chunks' bytes as read, before Annex B start codes become longer lengths, are counted,
    // so an index can't copy the file's bytes many times over.
    let mut budget = Budget::of(source);
    each_chunk(source, avi, index, &streams, from, limits, |c| {
        let read = u64::try_from(c.data.len()).unwrap_or(u64::MAX);
        budget.take(read, c.offset)?;
        let flow = if Some(c.stream) == video && c.offset < video_from {
            pieria_core::buffers::give(c.data);
            ControlFlow::Continue(())
        } else if Some(c.stream) == video {
            match order.as_mut() {
                Some(o) => o.take(c, &mut held, each)?,
                None => {
                    held.wait(c.time, c.keyframe, c.data);
                    held.send(vec![(c.time, c.time)], each)?
                }
            }
        } else {
            let at = i64::try_from(c.time.saturating_mul(audio_scale)).unwrap_or(i64::MAX);
            each(Packet {
                role: Role::Audio,
                pts: at,
                dts: at,
                duration: c.duration.checked_mul(audio_scale),
                keyframe: c.keyframe,
                data: c.data,
            })?
        };
        stopped = flow.is_break();
        Ok(flow)
    })?;
    if stopped {
        return Ok(());
    }
    let rest = match order.as_mut() {
        Some(o) => {
            if o.unpacked(&mut held, each)?.is_break() {
                return Ok(());
            }
            o.order.finish()
        }
        None => Vec::new(),
    };
    held.finish(rest, each).map(drop)
}

fn unsupported(what: &'static str) -> Error {
    Error::Unsupported { at: 0, what }
}

#[cfg(test)]
mod tests;
