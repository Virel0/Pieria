//! Reaching into the clusters from a place in the file: one cued block without the rest of its
//! cluster, and the first cluster after a byte in a file without cues.

use super::super::*;
use crate::CuePoint;

/// How much is read at once while looking for a cluster.
const STEP: usize = 64 * 1024;

/// The frame of the block `cue` points at, read without the blocks before it: the cluster's
/// header and timestamp, then the block where the cue puts it. `None` where the cue doesn't say
/// where in its cluster the block is, or something else is there: no block of the cue's track at
/// the cue's time, or a lace. A track whose frames can't be restored (encrypted, or compressed
/// otherwise than by header stripping or zlib) gives `None` too. Within `limits`.
pub fn cued_frame<S: Source + ?Sized>(
    source: &S,
    mkv: &Matroska,
    cue: &CuePoint,
    limits: &Limits,
) -> Result<Option<Frame>, Error> {
    let (Some(relative), Some(first)) = (cue.relative_position, mkv.first_cluster) else {
        return Ok(None);
    };
    let track = mkv.tracks.iter().find(|t| t.number == cue.track);
    let Some(restore) = track.and_then(restore) else {
        return Ok(None);
    };
    let source = Buffered::new(source);
    if cue.cluster_at < first {
        return Ok(None);
    }
    let Some((cluster, time)) = cluster_start(&source, cue.cluster_at, limits)? else {
        return Ok(None);
    };
    let at = cluster.data_at.saturating_add(relative);
    if cluster.end().is_some_and(|end| at >= end) {
        return Ok(None);
    }
    let Some(header) = header_at(&source, at)? else {
        return Ok(None);
    };
    let block = match header.id {
        ids::SIMPLE_BLOCK => simple_block(&source, &header, Some(time)).map(Some),
        ids::BLOCK_GROUP => block_group(&source, &header, Some(time), limits),
        _ => return Ok(None),
    };
    let block = match block {
        Err(Error::Invalid { .. } | Error::Truncated { .. }) => None,
        other => other?,
    };
    let wanted = |b: &Block| {
        b.track == cue.track && u64::try_from(b.timestamp) == Ok(cue.time) && b.lacing == 0
    };
    let Some(b) = block.filter(wanted) else {
        return Ok(None);
    };
    let mut data = vec![0; limits.allocation(b.data_len, b.data_at)?];
    read_exact_at(&source, b.data_at, &mut data)?;
    Ok(Some(Frame {
        track: b.track,
        timestamp: b.timestamp,
        keyframe: b.keyframe,
        duration: b.duration,
        lace: Lace::ALONE,
        discard_padding: b.discard_padding,
        additions: Vec::new(),
        data: restore.frame(&data, b.data_at, limits)?,
    }))
}

/// A cluster, from [`cluster_after`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FoundCluster {
    /// Where it starts in the file.
    pub at: u64,
    /// Where it ends, if it says.
    pub end: Option<u64>,
    /// Its timestamp, in the segment's ticks.
    pub time: u64,
}

/// The first cluster that starts at or after byte `from` of the file, looking no further than
/// `within` bytes on, from the file's first cluster if `from` is before it: for starting midway in a
/// file without cues. A cluster is known by its ID, a size that fits the file and the timestamp its
/// first few elements hold, so bytes of a frame that happen to read as the ID are passed over.
pub fn cluster_after<S: Source + ?Sized>(
    source: &S,
    mkv: &Matroska,
    from: u64,
    within: u64,
    limits: &Limits,
) -> Result<Option<FoundCluster>, Error> {
    let Some(first) = mkv.first_cluster else {
        return Ok(None);
    };
    let from = from.max(first);
    let end = mkv.segment_end.or(source.size()).unwrap_or(u64::MAX);
    let end = end.min(from.saturating_add(within));
    let id = ids::CLUSTER.to_be_bytes();
    // The last three bytes of each step again, for an ID cut across two.
    let mut bytes = vec![0; STEP + id.len() - 1];
    let mut at = from;
    while at < end {
        let have = fill(source, at, &mut bytes)?;
        let held = bytes.get(..have).unwrap_or_default();
        for (i, _) in held.windows(id.len()).enumerate().filter(|(_, w)| *w == id) {
            let place = at.saturating_add(as_u64(i));
            if place >= end {
                return Ok(None);
            }
            if let Some((header, time)) = cluster_start(source, place, limits)? {
                return Ok(Some(FoundCluster {
                    at: place,
                    end: header.end(),
                    time,
                }));
            }
        }
        if have < bytes.len() {
            break;
        }
        at = at.saturating_add(as_u64(STEP));
    }
    Ok(None)
}

/// The most elements without meaning passed over in one place.
const FILLING: usize = 64;

/// Where what stands at `at` goes on, past Void and CRC-32 elements, which hold nothing.
pub fn past_filling<S: Source + ?Sized>(source: &S, at: u64) -> Result<u64, Error> {
    let mut at = at;
    for _ in 0..FILLING {
        let filling = header_at(source, at)?.filter(|h| matches!(h.id, ids::VOID | ids::CRC_32));
        let Some(end) = filling.and_then(|h| h.end()) else {
            break;
        };
        at = end;
    }
    Ok(at)
}

/// The cluster at `at` and its timestamp, if one is there.
fn cluster_start<S: Source + ?Sized>(
    source: &S,
    at: u64,
    limits: &Limits,
) -> Result<Option<(Header, u64)>, Error> {
    let fits = |h: &Header| match (h.end(), source.size()) {
        (Some(end), Some(size)) => end <= size.saturating_add(TAIL),
        _ => true,
    };
    let Some(cluster) = header_at(source, at)?.filter(|h| h.id == ids::CLUSTER && fits(h)) else {
        return Ok(None);
    };
    let mut at = cluster.data_at;
    // Its timestamp comes first; only a checksum, its place or padding may come before.
    for _ in 0..4 {
        let Some(child) = header_at(source, at)? else {
            return Ok(None);
        };
        if child.id == ids::CLUSTER_TIMESTAMP {
            if child.size.is_none_or(|n| n > 8) {
                return Ok(None);
            }
            let body = match read_body(source, &child, limits) {
                Err(Error::Truncated { .. }) => return Ok(None),
                other => other?,
            };
            return Ok(Some((cluster, uint(&body, child.data_at)?)));
        }
        if matches!(child.id, ids::SIMPLE_BLOCK | ids::BLOCK_GROUP) {
            return Ok(None);
        }
        match child.end() {
            Some(next) => at = next,
            None => return Ok(None),
        }
    }
    Ok(None)
}

/// The element header at `at`, or `None` where nothing reads as one.
fn header_at<S: Source + ?Sized>(source: &S, at: u64) -> Result<Option<Header>, Error> {
    match read_header(source, at) {
        Ok(header) => Ok(Some(header)),
        Err(Error::Invalid { .. } | Error::Truncated { .. }) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Fills as much of `buf` as the source holds from `at`.
fn fill<S: Source + ?Sized>(source: &S, at: u64, buf: &mut [u8]) -> Result<usize, Error> {
    match read_exact_at(source, at, buf) {
        Ok(()) => Ok(buf.len()),
        Err(Error::Truncated { at: end }) => {
            Ok(usize::try_from(end.saturating_sub(at)).unwrap_or(0))
        }
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests;
