//! An inexpensive look at a cued frame, without loading the whole picture.

use super::*;
use crate::{CuePoint, Track};

pub(crate) mod place;

/// Read at most the first 16 KiB of a cluster and return the available
/// prefix of its cued frame and the frame's declared size. Require an
/// uncompressed, unlaced keyframe at the expected track and time. A
/// caller must still check the complete picture before using it. Deduct
/// the requested bytes from the caller's remaining scan budget.
pub fn cue_prefix<S: Source + ?Sized>(
    source: &S,
    mkv: &Matroska,
    cue: &CuePoint,
    track: &Track,
    limits: &Limits,
    budget: &mut u64,
) -> Result<(Vec<u8>, u64), Error> {
    let at = cue.cluster_at;
    let invalid = || Error::Unsupported {
        at,
        what: "an unavailable Matroska cue prefix",
    };
    if mkv.first_cluster.is_none_or(|first| at < first)
        || track.number != cue.track
        || track.encrypted
        || track.compression.is_some()
        || track.chained_compression
    {
        return Err(invalid());
    }
    let remain = source
        .size()
        .and_then(|n| n.checked_sub(at))
        .ok_or_else(invalid)?;
    let remain = mkv
        .segment_end
        .map_or(remain, |end| remain.min(end.saturating_sub(at)));
    // Leave enough room for the cluster header and leading parameter
    // sets. Use the relative position only to size the read, never to
    // skip verification of the actual block and timestamp.
    let window = cue
        .relative_position
        .map_or(8192, |n| n.saturating_add(4096))
        .min(16384)
        .min(remain);
    *budget = budget.checked_sub(window).ok_or_else(invalid)?;
    let mut bytes = vec![0; limits.allocation(window, at)?];
    read_exact_at(source, at, &mut bytes)?;
    let header = read_header(&bytes, 0)?;
    if header.id != ids::CLUSTER || header.end().is_some_and(|end| end > remain) {
        return Err(invalid());
    }
    let mut found = None;
    let bounded = Limits {
        max_allocation: limits.max_allocation.min(as_u64(bytes.len())),
        ..*limits
    };
    let _ = cluster(&bytes, (0, &header), &bounded, &mut 0, &mut |block| {
        if block.track != cue.track || u64::try_from(block.timestamp).ok() != Some(cue.time) {
            return Ok(ControlFlow::Continue(()));
        }
        if !block.keyframe || block.lacing != 0 || block.additions.is_some() {
            return Err(invalid());
        }
        let end = block
            .data_at
            .checked_add(block.data_len)
            .ok_or_else(invalid)?;
        if end > header.end().unwrap_or(remain) {
            return Err(invalid());
        }
        let start = usize::try_from(block.data_at).map_err(|_| invalid())?;
        let stop = usize::try_from(end).unwrap_or(usize::MAX).min(bytes.len());
        let prefix = bytes
            .get(start..stop)
            .filter(|p| !p.is_empty())
            .ok_or_else(invalid)?;
        found = Some((prefix.to_vec(), block.data_len));
        Ok(ControlFlow::Break(()))
    })
    .map_err(|err| match err {
        Error::Truncated { .. } if window < remain => invalid(),
        _ => err,
    })?;
    found.ok_or_else(invalid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn require_an_actual_matching_block_and_a_remaining_read_budget() {
        let bytes = include_bytes!("../../tests/files/h264-aac-srt.mkv").as_slice();
        let limits = Limits::default();
        let mkv = crate::read(bytes, &limits).unwrap();
        let mut cue = crate::read_cues(bytes, &mkv, &limits)
            .unwrap()
            .into_iter()
            .find(|c| c.track == 1)
            .unwrap();
        let mut track = mkv
            .tracks
            .iter()
            .find(|t| t.number == cue.track)
            .unwrap()
            .clone();
        let mut budget = 16_384;
        let (data, len) = cue_prefix(bytes, &mkv, &cue, &track, &limits, &mut budget).unwrap();
        assert!(!data.is_empty() && as_u64(data.len()) <= len);
        assert!(budget < 16_384);
        assert!(cue_prefix(bytes, &mkv, &cue, &track, &limits, &mut 0).is_err());
        cue.time += 1;
        assert!(cue_prefix(bytes, &mkv, &cue, &track, &limits, &mut 16_384).is_err());
        cue.time -= 1;
        track.encrypted = true;
        assert!(cue_prefix(bytes, &mkv, &cue, &track, &limits, &mut 16_384).is_err());
        track.encrypted = false;
        cue.cluster_at = 0;
        assert!(cue_prefix(bytes, &mkv, &cue, &track, &limits, &mut 16_384).is_err());
    }
}
