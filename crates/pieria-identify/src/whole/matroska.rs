//! Matroska and WebM: the blocks near the end, found through the cues, or all of them.

use std::ops::ControlFlow;

use pieria_core::{Error, Limits, Source};
use pieria_mkv::{Holds, Matroska, each_span};

use super::{Found, tolerance};
use crate::report::Depth;

/// How much of the clusters is stepped through from one place where not everything is read: a
/// small file whole, and the end of a larger one from its last cue if that's near enough.
const STRETCH: u64 = 32 * 1024 * 1024;
const NEAR: u64 = 256 * 1024 * 1024;

/// Whether the file is all there.
pub(super) fn whole<S: Source + ?Sized>(
    source: &S,
    depth: Depth,
    limits: &Limits,
) -> Result<Found, Error> {
    let mkv = pieria_mkv::read(source, limits)?;
    let size = source.size().unwrap_or(0);
    let expected = mkv.segment_end();
    let mut found = Found {
        cut_short: expected.map(|end| end > size),
        expected_size: expected,
        duration_ns: mkv.info.duration_ns,
        ..Found::default()
    };
    let all = depth == Depth::Everything || size <= STRETCH;
    let cues = if all {
        Vec::new()
    } else {
        cues(source, &mkv, size, limits)?
    };
    let last = cues.last().map(|c| c.1);
    if !all && last.is_none_or(|at| size.saturating_sub(at) > NEAR) {
        // Nothing says where the last clusters start.
        return Ok(found);
    }
    let ends = blocks(source, &mkv, last, u64::MAX, limits)?;
    let missing = || ends.iter().enumerate().filter(|e| e.1.is_none());
    found.open = !all && missing().next().is_some();
    if let Some(total) = found.duration_ns.filter(|_| found.open) {
        // A stream without a block after the last cue may still have had some shortly before.
        let near = total.saturating_sub(tolerance(total));
        let cue = cues.iter().rev().find(|c| c.0 <= near).map(|c| c.1);
        if cue.is_some() {
            let before = blocks(source, &mkv, cue, STRETCH, limits)?;
            let there = |i: usize| before.get(i).is_some_and(Option::is_some);
            found.near_end = missing().map(|(i, _)| (i, there(i))).collect();
        }
    }
    let ends = ends.into_iter().enumerate();
    found.ends = ends.filter_map(|(i, end)| Some((i, end?))).collect();
    Ok(found)
}

/// The cues' times in nanoseconds, and where their clusters start, in the file's order and as far
/// as the file still goes; none where they can't be read.
fn cues<S: Source + ?Sized>(
    source: &S,
    mkv: &Matroska,
    size: u64,
    limits: &Limits,
) -> Result<Vec<(u64, u64)>, Error> {
    let cues = match pieria_mkv::read_cues(source, mkv, limits) {
        Err(e @ Error::Read { .. }) => return Err(e),
        cues => cues.unwrap_or_default(),
    };
    let scale = mkv.info.timestamp_scale;
    let mut places: Vec<(u64, u64)> = cues
        .iter()
        .filter(|c| c.cluster_at < size)
        .map(|c| (c.time.saturating_mul(scale), c.cluster_at))
        .collect();
    places.sort_unstable_by_key(|c| c.1);
    Ok(places)
}

/// Where each track's blocks end, in nanoseconds by the track's place, from the cluster at `from`
/// on for `len` bytes.
fn blocks<S: Source + ?Sized>(
    source: &S,
    mkv: &Matroska,
    from: Option<u64>,
    len: u64,
    limits: &Limits,
) -> Result<Vec<Option<u64>>, Error> {
    let stop = from.map_or(u64::MAX, |at| at.saturating_add(len));
    let scale = mkv.info.timestamp_scale;
    let mut ends = vec![None; mkv.tracks.len()];
    each_span(source, mkv, from, limits, |span| {
        if let Holds::Block {
            track,
            timestamp,
            duration,
        } = span.holds
            && let Some(place) = mkv.tracks.iter().position(|t| t.number == track)
            && let Some(end) = ends.get_mut(place)
        {
            let shown = u64::try_from(timestamp).unwrap_or(0);
            let after = shown.saturating_add(duration.unwrap_or(0));
            *end = (*end).max(Some(after.saturating_mul(scale)));
        }
        if span.at < stop {
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break(())
        }
    })?;
    Ok(ends)
}
