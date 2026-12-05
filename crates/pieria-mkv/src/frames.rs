//! Every frame of chosen tracks, in the order the file stores them, for the jobs that read a
//! whole file or the rest of it from a cue point: remuxing and subtitle conversion.

use std::collections::HashMap;
use std::ops::ControlFlow;

use pieria_core::{Buffered, Error, Limits, Source, read_exact_at};

use crate::Matroska;
use crate::blocks::{Frame, frames, stripped_header, walk};

/// Calls `each` with every frame of `tracks`, in the order they're stored, from the cluster
/// starting at byte `from` of the file (a [`CuePoint::cluster_at`](crate::CuePoint)), or from
/// the first cluster, until the segment ends or `each` says to stop. Frames laced into one
/// block come one after another and share its timestamp. Tracks whose frames can't be read as
/// stored (compressed other than by header stripping, or encrypted) are refused, as copying
/// them would give wrong data. Within `limits`.
pub fn each_frame<S: Source + ?Sized>(
    source: &S,
    mkv: &Matroska,
    tracks: &[u64],
    from: Option<u64>,
    limits: &Limits,
    mut each: impl FnMut(Frame) -> Result<ControlFlow<()>, Error>,
) -> Result<(), Error> {
    let source = Buffered::new(source);
    let mut wanted: HashMap<u64, &[u8]> = HashMap::new();
    for &number in tracks {
        let track = mkv
            .tracks
            .iter()
            .find(|t| t.number == number)
            .ok_or(Error::Invalid {
                at: 0,
                what: "a track the file doesn't have",
            })?;
        let stripped = stripped_header(track).ok_or(Error::Unsupported {
            at: 0,
            what: "frames compressed or encrypted in the file",
        })?;
        wanted.insert(number, stripped);
    }
    let Some(first) = mkv.first_cluster else {
        return Ok(());
    };
    let start = from.unwrap_or(first);
    if start < first {
        return Err(Error::Invalid {
            at: start,
            what: "a cluster position before the first cluster",
        });
    }
    walk(&source, mkv, start, u64::MAX, limits, |b| {
        let Some(stripped) = wanted.get(&b.track) else {
            return Ok(ControlFlow::Continue(()));
        };
        let len = limits.allocation(b.data_len, b.data_at)?;
        let mut data = pieria_core::buffers::take(len);
        read_exact_at(&source, b.data_at, &mut data)?;
        // Most blocks hold one frame, stored whole: handed on as read, without a copy.
        if b.lacing == 0 && stripped.is_empty() {
            return each(Frame {
                track: b.track,
                timestamp: b.timestamp,
                keyframe: b.keyframe,
                duration: b.duration,
                data,
            });
        }
        for frame in frames(&data, b.lacing, b.data_at)? {
            let mut whole = Vec::with_capacity(stripped.len().saturating_add(frame.len()));
            whole.extend_from_slice(stripped);
            whole.extend_from_slice(frame);
            let next = each(Frame {
                track: b.track,
                timestamp: b.timestamp,
                keyframe: b.keyframe,
                duration: b.duration,
                data: whole,
            })?;
            if next.is_break() {
                return Ok(ControlFlow::Break(()));
            }
        }
        Ok(ControlFlow::Continue(()))
    })
}

#[cfg(test)]
mod tests;
