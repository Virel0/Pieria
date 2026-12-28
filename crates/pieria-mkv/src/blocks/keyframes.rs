//! A track's keyframes found by walking the clusters, for files without cues.

use std::ops::ControlFlow;

use pieria_core::{Buffered, Error, Limits, Source};

use super::walk;
use crate::Matroska;
use crate::ebml::as_u64;

/// The timestamps of every keyframe block of `track`, in the order they're stored, found by
/// walking all the clusters: for files without cues. Within `limits`.
pub fn keyframe_timestamps<S: Source + ?Sized>(
    source: &S,
    mkv: &Matroska,
    track: u64,
    limits: &Limits,
) -> Result<Vec<i64>, Error> {
    let source = Buffered::new(source);
    let Some(start) = mkv.first_cluster else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    let walked = walk(&source, mkv, start, u64::MAX, limits, |b| {
        if b.track == track && b.keyframe {
            b.held(&source)?;
            limits.elements(as_u64(out.len()).saturating_add(1), b.data_at)?;
            out.push(b.timestamp);
        }
        Ok(ControlFlow::Continue(()))
    });
    if mkv.cut_short(&source, &walked).is_none() {
        walked?;
    }
    Ok(out)
}

/// Where the cluster starts that holds `track`'s first keyframe block with this timestamp,
/// found by walking the clusters: for files without cues, whose frames are read from there with
/// [`each_frame`](crate::each_frame). Within `limits`.
pub fn keyframes_cluster<S: Source + ?Sized>(
    source: &S,
    mkv: &Matroska,
    track: u64,
    timestamp: i64,
    limits: &Limits,
) -> Result<Option<u64>, Error> {
    let source = Buffered::new(source);
    let Some(start) = mkv.first_cluster else {
        return Ok(None);
    };
    let mut found = None;
    let walked = walk(&source, mkv, start, u64::MAX, limits, |b| {
        if b.track != track || !b.keyframe || b.timestamp != timestamp {
            return Ok(ControlFlow::Continue(()));
        }
        b.held(&source)?;
        found = Some(b.cluster_at);
        Ok(ControlFlow::Break(()))
    });
    if mkv.cut_short(&source, &walked).is_none() {
        walked?;
    }
    Ok(found)
}
