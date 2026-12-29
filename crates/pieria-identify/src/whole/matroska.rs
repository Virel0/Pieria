//! Matroska and WebM: the blocks near the end, found through the cues, or all of them.

use std::collections::BTreeMap;
use std::ops::ControlFlow;

use pieria_core::{Error, Limits, Source};
use pieria_mkv::{Holds, Matroska, each_span};

use super::{Found, tolerance};
use crate::report::{Depth, Place};
use crate::stray::Stray;

/// How much of the clusters is stepped through from one place where not everything is read: a
/// small file whole, and the end of a larger one from its last cue if that's near enough.
const STRETCH: u64 = 32 * 1024 * 1024;
const NEAR: u64 = 256 * 1024 * 1024;

/// The most tracks that aren't listed kept apart.
const UNDECLARED: usize = 256;

/// Whether the file is all there.
pub(super) fn whole<S: Source + ?Sized>(
    source: &S,
    depth: Depth,
    limits: &Limits,
    stray: &mut Stray<'_, S>,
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
    if !all {
        // What comes before the first block, and what follows the segment.
        blocks(source, &mkv, (None, 0), limits, Some(stray))?;
    }
    if let Some(end) = expected {
        stray.block(Place::After, end, size)?;
    }
    let last = cues.last().map(|c| c.1);
    if !all && last.is_none_or(|at| size.saturating_sub(at) > NEAR) {
        // Nothing says where the last clusters start.
        return Ok(found);
    }
    let ends = blocks(source, &mkv, (last, u64::MAX), limits, Some(stray))?;
    let missing = || ends.iter().enumerate().filter(|e| e.1.is_none());
    found.open = !all && missing().next().is_some();
    if let Some(total) = found.duration_ns.filter(|_| found.open) {
        // A stream without a block after the last cue may still have had some shortly before.
        let near = total.saturating_sub(tolerance(total));
        let cue = cues.iter().rev().find(|c| c.0 <= near).map(|c| c.1);
        if cue.is_some() {
            let before = blocks::<S>(source, &mkv, (cue, STRETCH), limits, None)?;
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

/// Where each track's blocks end, in nanoseconds by the track's place, from the cluster at
/// `from`, or the start, on: for `len` bytes past the first block, and that one at least. What
/// belongs to no track or element goes to `stray`.
fn blocks<S: Source + ?Sized>(
    source: &S,
    mkv: &Matroska,
    (from, len): (Option<u64>, u64),
    limits: &Limits,
    mut stray: Option<&mut Stray<'_, S>>,
) -> Result<Vec<Option<u64>>, Error> {
    let size = source.size().unwrap_or(0);
    let scale = mkv.info.timestamp_scale;
    let mut ends = vec![None; mkv.tracks.len()];
    // The first block and the size of each track that isn't listed.
    let mut undeclared: BTreeMap<u64, (u64, u64)> = BTreeMap::new();
    let (mut stop, mut failed) = (None, None);
    each_span(source, mkv, from, limits, |span| {
        let place = match span.holds {
            Holds::Element => None,
            Holds::Padding { data_at } => Some((Place::Padding, data_at)),
            Holds::Unknown => Some((Place::UnknownPart, span.at)),
            Holds::Lost if span.end == size => Some((Place::After, span.at)),
            Holds::Lost => Some((Place::Between, span.at)),
            Holds::Block {
                track,
                timestamp,
                duration,
            } => {
                stop.get_or_insert(span.at.saturating_add(len));
                let listed = mkv.tracks.iter().position(|t| t.number == track);
                if let Some(end) = listed.and_then(|i| ends.get_mut(i)) {
                    let shown = u64::try_from(timestamp).unwrap_or(0);
                    let after = shown.saturating_add(duration.unwrap_or(0));
                    *end = (*end).max(Some(after.saturating_mul(scale)));
                } else if undeclared.len() < UNDECLARED || undeclared.contains_key(&track) {
                    let bytes = &mut undeclared.entry(track).or_insert((span.at, 0)).1;
                    *bytes = bytes.saturating_add(span.end - span.at);
                }
                None
            }
        };
        if let (Some((place, at)), Some(stray)) = (place, stray.as_deref_mut()) {
            let noted = match place {
                Place::Padding => stray.padding(at, span.end),
                place => stray.block(place, at, span.end),
            };
            failed = noted.err();
        }
        if failed.is_some() || stop.is_some_and(|stop| span.at >= stop) {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    })?;
    if let Some(stray) = stray {
        for (at, bytes) in undeclared.into_values() {
            stray.undeclared(at, bytes);
        }
    }
    failed.map_or(Ok(ends), Err)
}
