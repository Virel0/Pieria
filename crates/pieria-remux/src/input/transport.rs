//! A transport stream's video frames, and where reading from a later keyframe starts.
//!
//! A frame is a PES packet with a presentation time and the ones after it without: a muxer may
//! split a large picture over several. Times are 90 kHz ticks counted on from the file's earliest
//! across the 33-bit clock's wrap, as the probe counts them, so the file's timeline starts where
//! its clock does and not at zero.

use std::ops::ControlFlow;

use pieria_core::{Error, Limits, Source};
use pieria_headers::{h264, hevc, mpeg2, nal};
use pieria_ts::{
    Arrival, Payload, TransportStream, each_payload_between, each_payload_of, first_pts_between,
};

use super::{Packet, Role, Start, Wanted};

pub(crate) mod copy;
mod frames;
mod sets;

/// Ticks a second of a transport stream's clock.
pub(crate) const CLOCK: u32 = 90_000;
const MASK: u64 = (1 << 33) - 1;

/// The transport stream types of MPEG-2, H.264 and H.265 video (H.222.0, table 2-34).
const MPEG2: u8 = 0x02;
const H264: u8 = 0x1B;
const HEVC: u8 = 0x24;

/// How many bytes of a PES packet are looked at for a keyframe, as the probe looks: enough for
/// what comes before a picture's first slice.
const HEAD: usize = 4096;

/// How far past a time, in ticks, a stretch reaches for the frames shown up to it: frames are
/// stored in decode order, up to 16 of them before one shown sooner.
const REORDER: i64 = 2 * CLOCK as i64;

/// The stretch first read back from a time for its keyframe, in bytes; doubled until one's
/// found.
const STRETCH: u64 = 4 << 20;

/// A stretch this short is walked rather than halved.
const NEAR: u64 = 1 << 20;

/// What's said of a stream whose times fall: its pictures can't be placed by them.
pub(super) const JUMPS_BACK: &str = "a file whose clock jumps back";

pub(super) fn unsupported(what: &'static str) -> Error {
    Error::Unsupported { at: 0, what }
}

/// The file's earliest presentation time.
fn origin(ts: &TransportStream) -> u64 {
    let streams = ts.programs.iter().flat_map(|p| &p.streams);
    streams.filter_map(|s| s.first_pts).min().unwrap_or(0)
}

/// `time` on the file's timeline: within half the clock's range before `origin` it counts as
/// before.
fn unwrapped(origin: u64, time: u64) -> i64 {
    let ahead = time.wrapping_sub(origin) & MASK;
    let wrap = if ahead > MASK / 2 { 1 << 33 } else { 0 };
    let signed = |v: u64| i64::try_from(v).unwrap_or(0);
    signed(origin) + signed(ahead) - wrap
}

/// The stream with packet ID `id`, and its type.
fn stream(ts: &TransportStream, id: u64) -> Result<(u16, u8), Error> {
    ts.programs
        .iter()
        .flat_map(|p| &p.streams)
        .find(|s| u64::from(s.pid) == id)
        .map(|s| (s.pid, s.stream_type))
        .ok_or(unsupported("a stream the file doesn't have"))
}

/// Whether `data`, of a stream of `kind`, starts a keyframe.
fn is_keyframe(kind: u8, data: &[u8]) -> bool {
    let head = data.get(..HEAD).unwrap_or(data);
    match kind {
        MPEG2 => mpeg2::starts_keyframe(head),
        H264 => h264::starts_keyframe(head),
        HEVC => hevc::starts_keyframe(head),
        _ => false,
    }
}

/// Whether `data`, of a stream of `kind`, holds the headers its pictures are decoded with: the
/// sequence's, and in H.264 and HEVC every kind of parameter set. A stream may give them at its start alone, and decoding can't start at a keyframe
/// without them.
fn has_headers(kind: u8, data: &[u8]) -> bool {
    let head = data.get(..HEAD).unwrap_or(data);
    let units = |kind: &dyn Fn(u8) -> u8, wanted: &[u8]| {
        let units = nal::annex_b(head);
        let has = |w: &u8| {
            units
                .iter()
                .any(|u| u.first().is_some_and(|&b| kind(b) == *w))
        };
        wanted.iter().all(has)
    };
    match kind {
        MPEG2 => matches!(mpeg2::find_sequence(head), Ok(Some(_))),
        H264 => units(&|header| header & 0x1F, &[7, 8]),
        HEVC => units(&|header| (header >> 1) & 0x3F, &[32, 33, 34]),
        _ => false,
    }
}

/// When the stream with packet ID `id` starts, in 90 kHz ticks on the file's timeline: its first
/// presentation time, if it has any.
pub fn transport_time(ts: &TransportStream, id: u64) -> Option<i64> {
    let streams = ts.programs.iter().flat_map(|p| &p.streams);
    let first = streams
        .filter(|s| u64::from(s.pid) == id)
        .find_map(|s| s.first_pts)?;
    Some(unwrapped(origin(ts), first))
}

/// How many places of a file [`transport_rises`] looks at.
const PLACES: u64 = 16;

/// Refuses the stream with packet ID `id` where its times, at [`PLACES`] places spread over the
/// file and at its end, fall by more than frames are reordered: the clock jumped back somewhere
/// between, as where recordings are joined. One that fell and caught up again between two
/// places is only seen as it's read.
pub fn transport_rises<S: Source + ?Sized>(
    source: &S,
    ts: &TransportStream,
    id: u64,
) -> Result<(), Error> {
    let (pid, _) = stream(ts, id)?;
    let size = source.size().ok_or(unsupported("a file of unknown size"))?;
    let origin = origin(ts);
    let mut times = Vec::new();
    for place in 0..PLACES {
        let from = size / PLACES * place;
        let near = from..size.min(from.saturating_add(NEAR));
        times.push(first_pts_between(source, ts, pid, near)?);
    }
    let mut streams = ts.programs.iter().flat_map(|p| &p.streams);
    times.push(streams.find(|s| s.pid == pid).and_then(|s| s.last_pts));
    let mut latest = i64::MIN;
    for time in times.into_iter().flatten().map(|t| unwrapped(origin, t)) {
        if time < latest.saturating_sub(REORDER) {
            return Err(unsupported(JUMPS_BACK));
        }
        latest = latest.max(time);
    }
    Ok(())
}

/// Calls `each` with the video frames of `tracks`, as [`each_packet`](super::each_packet) does.
/// Audio is refused: its frames don't start with their packets, and aren't cut out here.
pub(super) fn each<S: Source + ?Sized>(
    source: &S,
    ts: &TransportStream,
    tracks: Wanted,
    start: Option<Start>,
    limits: &Limits,
    each: &mut impl FnMut(Packet) -> Result<ControlFlow<()>, Error>,
) -> Result<(), Error> {
    if tracks.audio.is_some() {
        return Err(unsupported("copying audio from a transport stream"));
    }
    let id = tracks.video.ok_or(unsupported("no stream to read"))?;
    let (pid, kind) = stream(ts, id)?;
    let origin = origin(ts);
    let mut held: Option<Packet> = None;
    let mut stopped = false;
    let bytes = start.map_or(0, |s| s.at)..u64::MAX;
    each_payload_between(source, ts, pid, bytes, limits, |p, marked| {
        let Some(pts) = p.pts else {
            // What comes before the first time belongs to a picture that was cut.
            if let Some(h) = held.as_mut() {
                let whole = h.data.len().saturating_add(p.data.len());
                limits.allocation(u64::try_from(whole).unwrap_or(u64::MAX), p.offset)?;
                h.data.extend_from_slice(&p.data);
            }
            return Ok(ControlFlow::Continue(()));
        };
        let mut data = pieria_core::buffers::take(0);
        data.extend_from_slice(&p.data);
        let next = Packet {
            role: Role::Video,
            pts: unwrapped(origin, pts),
            dts: unwrapped(origin, p.dts.unwrap_or(pts)),
            duration: None,
            keyframe: marked || is_keyframe(kind, &p.data),
            data,
        };
        let Some(whole) = held.replace(next) else {
            return Ok(ControlFlow::Continue(()));
        };
        let flow = each(whole)?;
        stopped = flow.is_break();
        Ok(flow)
    })?;
    match held {
        Some(last) if !stopped => each(last).map(drop),
        _ => Ok(()),
    }
}

/// Where to read video stream `id` from for the picture shown at `time` (in ticks on the file's
/// timeline): its last whole keyframe shown at or before that which has the headers it's decoded with,
/// or none where no such keyframe is.
///
/// A transport stream has no index, so the place is found by halving the file, its times
/// taken to rise from start to end, and the keyframe by reading back from there. Where what's
/// read shows that they don't, as in recordings joined end to end, that's refused.
pub fn transport_start<S: Source + ?Sized>(
    source: &S,
    ts: &TransportStream,
    id: u64,
    time: i64,
    limits: &Limits,
) -> Result<Option<Start>, Error> {
    let (pid, kind) = stream(ts, id)?;
    let origin = origin(ts);
    let end = past(source, ts, pid, (origin, time.saturating_add(REORDER)))?;
    let mut stretch = STRETCH;
    loop {
        let from = end.saturating_sub(stretch);
        let mut found = None;
        let mut rises = Rises::default();
        let look = |p: &Payload, how: Arrival| {
            let Some(pts) = p.pts.map(|t| unwrapped(origin, t)) else {
                return Ok(ControlFlow::Continue(()));
            };
            if !rises.next(pts, p.dts.map(|t| unwrapped(origin, t))) {
                return Err(unsupported(JUMPS_BACK));
            }
            let keyframe = how.marked || is_keyframe(kind, &p.data);
            // The headers of a picture that lost packets may be cut short.
            if pts <= time && keyframe && !how.broken && has_headers(kind, &p.data) {
                found = Some(Start {
                    at: p.offset,
                    keyframe_pts: pts,
                });
            }
            Ok(ControlFlow::Continue(()))
        };
        each_payload_of(source, ts, &[pid], from..end, limits, look)?;
        if found.is_some() || from == 0 {
            return Ok(found);
        }
        stretch = stretch.saturating_mul(2);
    }
}

/// The most frames stored after one that's shown later than they are (H.264's and H.265's largest
/// picture buffers).
const REORDERED: u32 = 16;

/// Whether a stream's times rise as its frames are stored.
#[derive(Default)]
struct Rises {
    /// Whether a frame has given a decoding time.
    stated: bool,
    /// The latest time so far.
    latest: Option<i64>,
    /// The frames since the one that had it.
    since: u32,
}

impl Rises {
    /// Whether they still do with a frame shown at `pts` and decoded at `dts`, if given. A frame
    /// without one is decoded when it's shown (H.222.0, 2.4.3.7). But some muxers never give any, and
    /// their frames' times fall where they're shown out of order: for a few frames, where a clock
    /// that jumped back stays behind.
    fn next(&mut self, pts: i64, dts: Option<i64>) -> bool {
        if dts.is_some() && !self.stated {
            *self = Self {
                stated: true,
                ..Self::default()
            };
        }
        let time = dts.unwrap_or(pts);
        let latest = *self.latest.get_or_insert(time);
        if time >= latest {
            (self.latest, self.since) = (Some(time), 0);
            return true;
        }
        self.since += 1;
        !self.stated && self.since <= REORDERED && time >= latest.saturating_sub(REORDER)
    }
}

/// A byte of the file from which every frame of stream `pid` is shown after `time`, or its end:
/// at most [`NEAR`] past the first such frame.
fn past<S: Source + ?Sized>(
    source: &S,
    ts: &TransportStream,
    pid: u16,
    (origin, time): (u64, i64),
) -> Result<u64, Error> {
    let size = source.size().ok_or(unsupported("a file of unknown size"))?;
    let (mut low, mut high) = (0, size);
    // The earliest and latest times the frames between them can have.
    let (mut least, mut most) = (i64::MIN, i64::MAX);
    while high - low > NEAR {
        let middle = low + (high - low) / 2;
        let first = first_pts_between(source, ts, pid, middle..high)?;
        let first = first.map(|t| unwrapped(origin, t));
        if first.is_some_and(|t| t < least || t > most) {
            return Err(unsupported(JUMPS_BACK));
        }
        match first {
            Some(t) if t <= time => (low, least) = (middle, t.saturating_sub(REORDER)),
            // Past it, or no frame starts from here on.
            Some(t) => (high, most) = (middle, t.saturating_add(REORDER)),
            None => high = middle,
        }
    }
    Ok(high)
}

#[cfg(test)]
mod tests;
