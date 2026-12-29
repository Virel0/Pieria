//! A video stream's keyframes, with the times they're shown. The file stores when each frame is
//! decoded. An H.264 stream's frames are shown in the order of their picture order counts
//! ([`H264Order`]), the first of them as many frames after it's decoded as the stream says it
//! reorders, which is when ffmpeg's decoder shows them (`docs/observations/asf.md`). Other
//! codecs' keyframes are given at their decode time.

use std::ops::ControlFlow;

use pieria_avi::{H264Order, VideoCodec, video_codec};
use pieria_core::{Error, Limits, Source};
use pieria_headers::{config, h264, nal};

use crate::{Asf, Format, Frame, each_frame};

/// An H.264 sequence parameter set's NAL unit type (ITU-T H.264, table 7-1).
const SPS: u8 = 7;

/// One keyframe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Keyframe {
    /// Where the data packet it starts in is in the file.
    pub offset: u64,
    /// When it's decoded, in milliseconds from the file's start.
    pub decode: i64,
    /// When it's shown, likewise.
    pub time: i64,
}

/// The keyframes of the video stream `stream` (its place in [`Asf::streams`]), in decode order.
/// The whole file is read, as its index names a keyframe a second at most.
pub fn keyframes<S: Source + ?Sized>(
    source: &S,
    asf: &Asf,
    stream: usize,
    limits: &Limits,
) -> Result<Vec<Keyframe>, Error> {
    let extra = match asf.streams.get(stream).map(|s| &s.format) {
        Some(Format::Video(b)) if video_codec(b.compression) == VideoCodec::H264 => Some(&b.extra),
        _ => None,
    };
    let mut order: Option<Order> = None;
    let mut found = Vec::new();
    let mut times = Vec::new();
    each_frame(source, asf, &[stream], 0, limits, |frame| {
        let place = times.len();
        limits.elements(place as u64 + 1, frame.offset)?;
        times.push(frame.time);
        if frame.keyframe {
            found.push((
                place,
                Keyframe {
                    offset: frame.offset,
                    decode: frame.time,
                    time: frame.time,
                },
            ));
        }
        if let Some(extra) = extra {
            order
                .get_or_insert_with(|| Order::new(extra, &frame, limits))
                .push(place, &frame);
        }
        Ok(ControlFlow::Continue(()))
    })?;
    if let Some(order) = order {
        let (shown, delay) = order.finish();
        for (place, key) in &mut found {
            if let Some(&n) = shown.get(*place) {
                key.time = time_of(&times, n.saturating_add(delay)).unwrap_or(key.decode);
            }
        }
    }
    Ok(found.into_iter().map(|(_, key)| key).collect())
}

/// The time of frame number `n` by `times`, those past the last one going on at the last two's
/// pace.
fn time_of(times: &[i64], n: usize) -> Option<i64> {
    if let Some(&time) = times.get(n) {
        return Some(time);
    }
    let last = *times.last()?;
    let before = times.len().checked_sub(2).and_then(|i| times.get(i));
    let gap = before.map_or(0, |&b| last.saturating_sub(b));
    let past = i64::try_from(n - (times.len() - 1)).unwrap_or(i64::MAX);
    Some(last.saturating_add(gap.saturating_mul(past)))
}

/// Which frames of an H.264 stream are shown when.
struct Order {
    order: H264Order,
    /// The size of the length before each NAL unit, where they don't follow start codes.
    lengths: Option<u8>,
    /// How many frames after it's decoded the first frame is shown.
    delay: usize,
    /// For each frame in decode order, its place in the order shown.
    shown: Vec<usize>,
}

impl Order {
    /// The order of a stream whose setup data is `extra` and first frame is `first`.
    fn new(extra: &[u8], first: &Frame, limits: &Limits) -> Self {
        // Setup data as MP4 stores it, which a copy from MP4 keeps, starts with its version, 1;
        // start codes start with a 0.
        let record = config::parse_avc_config(extra)
            .ok()
            .filter(|_| extra.first() == Some(&1));
        let lengths = record.as_ref().map(|r| r.nal_length_size);
        let mut setup = match &record {
            Some(r) => start_coded(r.sps.iter().chain(&r.pps).map(|unit| &**unit)),
            None => extra.to_vec(),
        };
        setup.extend_from_slice(&annex_b(&first.data, lengths));
        let sps = nal::annex_b(&setup)
            .into_iter()
            .find(|u| u.first().is_some_and(|h| h & 0x1F == SPS))
            .and_then(|u| h264::parse_sps(u).ok());
        let delay = sps.and_then(|s| s.max_num_reorder_frames).unwrap_or(0);
        Self {
            order: H264Order::new(&setup, *limits),
            lengths,
            delay: usize::try_from(delay).unwrap_or(0),
            shown: Vec::new(),
        }
    }

    /// Takes the frame in place `place` in decode order.
    fn push(&mut self, place: usize, frame: &Frame) {
        self.shown.push(place);
        let known = self
            .order
            .push(place as u64, &annex_b(&frame.data, self.lengths));
        self.place(known);
    }

    fn place(&mut self, known: Vec<(u64, u64)>) {
        for (decoded, shown) in known {
            let slot = usize::try_from(decoded)
                .ok()
                .and_then(|n| self.shown.get_mut(n));
            if let (Some(slot), Ok(shown)) = (slot, usize::try_from(shown)) {
                *slot = shown;
            }
        }
    }

    /// Each frame's place in the order shown, and how many frames late the first is.
    fn finish(mut self) -> (Vec<usize>, usize) {
        let known = self.order.finish();
        self.place(known);
        (self.shown, self.delay)
    }
}

/// `data` with its NAL units after start codes: as it is, or taken from after their `lengths`.
fn annex_b(data: &[u8], lengths: Option<u8>) -> std::borrow::Cow<'_, [u8]> {
    match lengths {
        Some(size) => start_coded(
            nal::length_prefixed(data, size)
                .unwrap_or_default()
                .into_iter(),
        )
        .into(),
        None => data.into(),
    }
}

fn start_coded<'a>(units: impl Iterator<Item = &'a [u8]>) -> Vec<u8> {
    units.flat_map(|u| [&[0, 0, 1], u].concat()).collect()
}

#[cfg(test)]
mod tests;
