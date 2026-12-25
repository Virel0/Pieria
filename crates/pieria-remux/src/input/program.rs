//! A program stream's MPEG-2 video frames, and where reading from a later keyframe starts.
//!
//! `pieria-ts` cuts the frames out of the packets and gives each its time, stated or counted from
//! the nearest stated one, on the file's timeline: its clock carried on across the 33-bit wrap.

use std::ops::ControlFlow;

use pieria_core::{Error, Limits, Source};
use pieria_ts::ps::{ProgramStream, each_picture_at, keyframe_before};

use super::transport::{JUMPS_BACK, unsupported};
use super::{Packet, Role, Start, Wanted};

/// The number of the stream `id`.
fn number(ps: &ProgramStream, id: u64) -> Result<u16, Error> {
    let stream = ps.streams.iter().find(|s| u64::from(s.id) == id);
    stream
        .map(|s| s.id)
        .ok_or(unsupported("a stream the file doesn't have"))
}

/// When stream `id` starts, in 90 kHz ticks on the file's timeline: its first presentation time,
/// if it has any.
pub fn program_time(ps: &ProgramStream, id: u64) -> Option<i64> {
    let stream = ps.streams.iter().find(|s| u64::from(s.id) == id)?;
    stream.first_pts
}

/// Refuses a file whose clock was seen to start again, as where program streams are joined: its
/// sound and picture needn't end together there. One that wasn't is only seen as it's read.
pub fn program_rises(ps: &ProgramStream) -> Result<(), Error> {
    if ps.restarts() {
        return Err(unsupported(JUMPS_BACK));
    }
    Ok(())
}

/// Calls `each` with the video frames of `tracks`, as [`each_packet`](super::each_packet) does.
/// Frames before the first time aren't given: they belong to a group that was cut.
pub(super) fn each<S: Source + ?Sized>(
    source: &S,
    ps: &ProgramStream,
    tracks: Wanted,
    start: Option<Start>,
    limits: &Limits,
    each: &mut impl FnMut(Packet) -> Result<ControlFlow<()>, Error>,
) -> Result<(), Error> {
    if tracks.audio.is_some() {
        return Err(unsupported("copying audio from a program stream"));
    }
    let id = number(ps, tracks.video.ok_or(unsupported("no stream to read"))?)?;
    let mut skip_until = start.map(|s| s.keyframe_pts);
    let from = start.map_or(0, |s| s.at);
    each_picture_at(source, ps, id, from, limits, |p| {
        let Some(pts) = p.pts else {
            return Ok(ControlFlow::Continue(()));
        };
        if skip_until.is_some_and(|key| !p.keyframe || pts != key) {
            return Ok(ControlFlow::Continue(()));
        }
        skip_until = None;
        each(Packet {
            role: Role::Video,
            pts,
            dts: p.dts.unwrap_or(pts),
            duration: None,
            keyframe: p.keyframe,
            data: p.data,
        })
    })
}

/// Where to read video stream `id` from for the picture shown at `time` (in ticks on the file's
/// timeline): its last keyframe shown at or before that which has the sequence header with it, or
/// none where no such keyframe is. A program stream has no index, so the place is found by halving
/// the file on its packs' clock references, and lies some seconds before the keyframe.
pub fn program_start<S: Source + ?Sized>(
    source: &S,
    ps: &ProgramStream,
    id: u64,
    time: i64,
    limits: &Limits,
) -> Result<Option<Start>, Error> {
    let found = keyframe_before(source, ps, number(ps, id)?, time, limits)?;
    Ok(found.map(|(at, keyframe_pts)| Start { at, keyframe_pts }))
}

#[cfg(test)]
mod tests;
