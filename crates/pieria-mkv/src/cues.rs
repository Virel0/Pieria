//! The cues: where playback can start (RFC 9559, section 5.1.5).

use pieria_core::{Error, Limits};

use crate::ebml::{Child, as_u64, children, uint};
use crate::ids;

/// A point the cues say playback can start from, for one track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CuePoint {
    /// When, in ticks of the segment's [`timestamp_scale`](crate::Info::timestamp_scale).
    pub time: u64,
    /// The track's number.
    pub track: u64,
    /// Where the cluster holding the point starts, in bytes from the start of the file.
    pub cluster_at: u64,
    /// Where the point's block starts inside the cluster's data, if the file says.
    pub relative_position: Option<u64>,
}

/// The cue points in a Cues element's `body`, one per track position, in the file's order.
/// Cluster positions in the file count from `segment_at`, the start of the segment's data.
pub(crate) fn parse(
    body: &[u8],
    at: u64,
    segment_at: u64,
    limits: &Limits,
) -> Result<Vec<CuePoint>, Error> {
    let mut points = Vec::new();
    for point in children(body, at) {
        let point = point?;
        if point.id != ids::CUE_POINT {
            continue;
        }
        let mut time = None;
        let mut positions = Vec::new();
        for child in children(point.body, point.at) {
            let child = child?;
            match child.id {
                ids::CUE_TIME => time = Some(uint(child.body, child.at)?),
                ids::CUE_TRACK_POSITIONS => positions.push(child),
                _ => {}
            }
        }
        let time = time.ok_or(Error::Invalid {
            at: point.at,
            what: "a cue point without a time",
        })?;
        for position in positions {
            limits.elements(as_u64(points.len()).saturating_add(1), position.at)?;
            points.push(track_position(&position, time, segment_at)?);
        }
    }
    Ok(points)
}

fn track_position(position: &Child<'_>, time: u64, segment_at: u64) -> Result<CuePoint, Error> {
    let (mut track, mut cluster, mut relative) = (0, None, None);
    for child in children(position.body, position.at) {
        let Child { id, body: b, at } = child?;
        match id {
            ids::CUE_TRACK => track = uint(b, at)?,
            ids::CUE_CLUSTER_POSITION => cluster = Some(uint(b, at)?),
            ids::CUE_RELATIVE_POSITION => relative = Some(uint(b, at)?),
            _ => {}
        }
    }
    let cluster_at = cluster
        .and_then(|c| segment_at.checked_add(c))
        .filter(|_| track != 0)
        .ok_or(Error::Invalid {
            at: position.at,
            what: "a cue without a track or a cluster position",
        })?;
    Ok(CuePoint {
        time,
        track,
        cluster_at,
        relative_position: relative,
    })
}

#[cfg(test)]
mod tests;
