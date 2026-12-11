//! The cues (RFC 9559, section 5.1.5), written after the clusters once every point is known.

use pieria_core::Error;

use super::element::{master, uint};
use crate::ids;

/// A place playback can start, for one track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Cue {
    /// When, in the segment's ticks.
    pub(crate) time: u64,
    pub(crate) track: u64,
    /// Where the cluster starts, from the start of the segment's data.
    pub(crate) cluster: u64,
    /// Where the block starts, from the start of the cluster's data.
    pub(crate) relative: u64,
    /// How long the block lasts, for a subtitle.
    pub(crate) duration: Option<u64>,
}

/// Appends one CuePoint for `cues`, which share a time, with a CueTrackPositions for each.
pub(crate) fn point(out: &mut Vec<u8>, cues: &[Cue]) -> Result<(), Error> {
    let Some(first) = cues.first() else {
        return Ok(());
    };
    master(out, ids::CUE_POINT, |p| {
        uint(p, ids::CUE_TIME, first.time)?;
        cues.iter().try_for_each(|cue| {
            master(p, ids::CUE_TRACK_POSITIONS, |m| {
                uint(m, ids::CUE_TRACK, cue.track)?;
                uint(m, ids::CUE_CLUSTER_POSITION, cue.cluster)?;
                uint(m, ids::CUE_RELATIVE_POSITION, cue.relative)?;
                match cue.duration {
                    Some(duration) => uint(m, ids::CUE_DURATION, duration),
                    None => Ok(()),
                }
            })
        })
    })
}
