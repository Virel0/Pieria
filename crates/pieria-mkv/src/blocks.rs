//! The frames in a file's clusters (RFC 9559, sections 5.1.3 and 10): SimpleBlocks and
//! BlockGroups, their headers, and the three kinds of lacing; [`crate::compressed`] restores
//! frames compressed in the file.
//!
//! Clusters are walked by their element headers through a [`Buffered`] source, so stepping over
//! the blocks of other tracks costs a few reads per 64 KiB, not one each; only the frames wanted
//! are read whole.

use std::collections::HashMap;
use std::ops::ControlFlow;

use pieria_core::{Buffered, Error, Limits, Source, read_exact_at};

use crate::compressed::{Restore, restore};
use crate::cut::TAIL;
use crate::ebml::{Header, as_u64, children, number, read_body, read_header, sint, uint};
use crate::{Matroska, ids};

pub(crate) mod additions;
pub(crate) mod cue;
mod keyframes;

pub use keyframes::{keyframe_timestamps, keyframes_cluster};

/// How far past the first cluster [`first_frames`] looks.
const SCAN: u64 = 32 * 1024 * 1024;

/// The most a SimpleBlock's header takes: an eight-byte track number, the timestamp and flags.
const MAX_BLOCK_HEADER: usize = 8 + 2 + 1;

/// One frame of a track.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// Its track's number.
    pub track: u64,
    /// When its block is shown, in the segment's timestamp units (`timestamp_scale`
    /// nanoseconds): the cluster's timestamp plus the block's. Frames laced into one block
    /// share it.
    pub timestamp: i64,
    /// Whether playback can start at its block: from a SimpleBlock's flag, or for a BlockGroup,
    /// whether it references no other block.
    pub keyframe: bool,
    /// How long its block lasts, in the same units, where a BlockGroup's BlockDuration says:
    /// subtitles carry one; audio and video usually don't (section 10.2).
    pub duration: Option<u64>,
    /// Where it sits among the frames laced into its block.
    pub lace: Lace,
    /// Nanoseconds of padding a BlockGroup's DiscardPadding says its audio carries, to be
    /// dropped after decoding: from the block's end where positive, from its start where
    /// negative (section 5.1.3.5.6). An encoder's padding at the end of a stream.
    pub discard_padding: Option<i64>,
    /// The data a BlockGroup's BlockAdditions carry beside its block, such as HDR10+ metadata
    /// or a VP9 picture's alpha channel, given with the block's first frame (lace index 0) and
    /// left empty on the others.
    pub additions: Vec<BlockMore>,
    /// The frame, with any stripped header put back or zlib compression undone.
    pub data: Vec<u8>,
}

/// One piece of data a block carries beside its frames: a BlockMore element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockMore {
    /// Which addition it is (BlockAddID, 1 when the file doesn't say), as the track's
    /// [`BlockAddition`](crate::BlockAddition) mappings name it.
    pub id: u64,
    /// The data (BlockAdditional).
    pub data: Vec<u8>,
}

/// Where a frame sits among the frames laced into its block (RFC 9559, section 10.3), so a
/// reader can place each within the block's duration without holding the block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lace {
    /// Its place in the block, from 0.
    pub index: u16,
    /// How many frames the block holds: 1 without lacing, at most 256.
    pub count: u16,
}

impl Lace {
    /// A block's only frame.
    pub(crate) const ALONE: Self = Self { index: 0, count: 1 };

    /// Each of a block's `count` frames, in order.
    pub(crate) fn all(count: usize) -> impl Iterator<Item = Self> {
        let count = u16::try_from(count).unwrap_or(u16::MAX);
        (0..count).map(move |index| Self { index, count })
    }
}

/// A block's header, as the cluster walk finds it.
pub(crate) struct Block {
    pub(crate) track: u64,
    pub(crate) timestamp: i64,
    pub(crate) keyframe: bool,
    pub(crate) duration: Option<u64>,
    pub(crate) discard_padding: Option<i64>,
    /// Where a BlockGroup's BlockAdditions element's data starts, and how many bytes it takes:
    /// read by [`additions::read`] only for the frames handed out.
    pub(crate) additions: Option<(u64, u64)>,
    pub(crate) lacing: u8,
    /// Where the cluster holding it starts; the cluster walk fills it in.
    pub(crate) cluster_at: u64,
    /// Where the block's lacing and frames start, and how many bytes they take.
    pub(crate) data_at: u64,
    pub(crate) data_len: u64,
}

impl Block {
    /// An error unless the file holds all of the block's frames.
    fn held<S: Source + ?Sized>(&self, source: &S) -> Result<(), Error> {
        match source.size() {
            Some(size) if self.data_at.saturating_add(self.data_len) > size => {
                Err(Error::Truncated { at: size })
            }
            _ => Ok(()),
        }
    }
}

/// The first `per_track` frames of each of `tracks`, in the order they're stored, looking no
/// further than 32 MiB past the first cluster, within `limits`. Tracks whose frames are
/// compressed other than by header stripping or zlib, or encrypted, give none.
pub fn first_frames<S: Source + ?Sized>(
    source: &S,
    mkv: &Matroska,
    tracks: &[u64],
    per_track: usize,
    limits: &Limits,
) -> Result<Vec<Frame>, Error> {
    let source = Buffered::new(source);
    let mut wanted: HashMap<u64, (usize, Restore<'_>)> = HashMap::new();
    for t in mkv.tracks.iter().filter(|t| tracks.contains(&t.number)) {
        if let Some(restore) = restore(t)
            && per_track > 0
        {
            wanted.insert(t.number, (per_track, restore));
        }
    }
    let Some(start) = mkv.first_cluster else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    let walked = walk(
        &source,
        mkv,
        start,
        start.saturating_add(SCAN),
        limits,
        |b| {
            let Some((left, restore)) = wanted.get_mut(&b.track).filter(|(l, _)| *l > 0) else {
                return Ok(ControlFlow::Continue(()));
            };
            let len = limits.allocation(b.data_len, b.data_at)?;
            let mut data = vec![0; len];
            read_exact_at(&source, b.data_at, &mut data)?;
            let laced = frames(&data, b.lacing, b.data_at)?;
            let laces = Lace::all(laced.len());
            let mut additions = additions::read(&source, b.additions, limits)?;
            for ((frame, at), lace) in placed(laced, b.data_at, data.len()).zip(laces) {
                if *left == 0 {
                    break;
                }
                *left -= 1;
                out.push(Frame {
                    track: b.track,
                    timestamp: b.timestamp,
                    keyframe: b.keyframe,
                    duration: b.duration,
                    lace,
                    discard_padding: b.discard_padding,
                    additions: std::mem::take(&mut additions),
                    data: restore.frame(frame, at, limits)?,
                });
            }
            let done = wanted.values().all(|(l, _)| *l == 0);
            Ok(if done {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            })
        },
    );
    if mkv.cut_short(&source, &walked).is_none() {
        walked?;
    }
    Ok(out)
}

/// `frames`, each with the byte of the file it starts at: they fill the end of a block's
/// `len` bytes of data, which start at `data_at`.
pub(crate) fn placed(
    frames: Vec<&[u8]>,
    data_at: u64,
    len: usize,
) -> impl Iterator<Item = (&[u8], u64)> {
    let laces = len.saturating_sub(frames.iter().map(|f| f.len()).sum());
    let mut at = data_at.saturating_add(as_u64(laces));
    frames.into_iter().map(move |f| {
        let start = at;
        at = at.saturating_add(as_u64(f.len()));
        (f, start)
    })
}

/// Calls `each` with every block in the clusters from `from` up to `to` (or the segment's end),
/// until it says to stop.
pub(crate) fn walk<S: Source + ?Sized>(
    source: &S,
    mkv: &Matroska,
    from: u64,
    to: u64,
    limits: &Limits,
    mut each: impl FnMut(Block) -> Result<ControlFlow<()>, Error>,
) -> Result<(), Error> {
    let end = mkv
        .segment_end
        .or(source.size())
        .unwrap_or(u64::MAX)
        .min(to);
    let mut at = from;
    let mut step = 0u64;
    while at < end {
        let header = match read_header(source, at) {
            Err(Error::Truncated { .. }) => return Ok(()),
            other => other?,
        };
        if header.id != ids::CLUSTER {
            match header.end() {
                Some(next) => at = next,
                None => return Ok(()),
            }
            continue;
        }
        match cluster(source, (at, &header), limits, &mut step, &mut each)? {
            ControlFlow::Break(()) => return Ok(()),
            ControlFlow::Continue(next) => at = next,
        }
    }
    Ok(())
}

/// Walks one cluster's children, calling `each` with its blocks; says where the next top-level
/// element starts, or that `each` asked to stop.
fn cluster<S: Source + ?Sized>(
    source: &S,
    (cluster_at, header): (u64, &Header),
    limits: &Limits,
    step: &mut u64,
    each: &mut impl FnMut(Block) -> Result<ControlFlow<()>, Error>,
) -> Result<ControlFlow<(), u64>, Error> {
    let end = header.end();
    let mut timestamp = None;
    let mut at = header.data_at;
    loop {
        if end.is_some_and(|e| at >= e) {
            break;
        }
        let child = match read_header(source, at) {
            Err(Error::Truncated { .. }) if end.is_none() => break,
            other => other?,
        };
        // A cluster of unknown size ends where an element that can't be its child begins.
        if end.is_none() && is_top_level(child.id) {
            break;
        }
        // Taken for a child nobody knows, it would hide its frames.
        if child.id == ids::CLUSTER {
            return Err(Error::Invalid {
                at,
                what: "a cluster inside a cluster",
            });
        }
        if let (Some(next), Some(size)) = (child.end(), source.size())
            && next > size
            && size.saturating_sub(at) > TAIL
        {
            return Err(Error::Invalid {
                at,
                what: "an element running far past the end of the file",
            });
        }
        *step = step.saturating_add(1);
        limits.elements(*step, at)?;
        let block = match child.id {
            ids::CLUSTER_TIMESTAMP => {
                timestamp = Some(uint(&read_body(source, &child, limits)?, child.data_at)?);
                None
            }
            ids::SIMPLE_BLOCK => Some(simple_block(source, &child, timestamp)?),
            ids::BLOCK_GROUP => block_group(source, &child, timestamp, limits)?,
            _ => None,
        };
        if let Some(mut b) = block {
            b.cluster_at = cluster_at;
            if each(b)?.is_break() {
                return Ok(ControlFlow::Break(()));
            }
        }
        at = child.end().ok_or(Error::Invalid {
            at,
            what: "an element of unknown size inside a cluster",
        })?;
    }
    Ok(ControlFlow::Continue(end.unwrap_or(at)))
}

/// A SimpleBlock's header, read from its first bytes.
pub(crate) fn simple_block<S: Source + ?Sized>(
    source: &S,
    child: &Header,
    cluster_timestamp: Option<u64>,
) -> Result<Block, Error> {
    let size = child.size.unwrap_or(0);
    let mut head = [0; MAX_BLOCK_HEADER];
    let len = usize::try_from(size)
        .unwrap_or(usize::MAX)
        .min(MAX_BLOCK_HEADER);
    let head = head.get_mut(..len).unwrap_or_default();
    read_exact_at(source, child.data_at, head)?;
    let (track, relative, flags, header_len) = block_header(head, child.data_at)?;
    Ok(Block {
        track,
        timestamp: timestamp(cluster_timestamp, relative, child.data_at)?,
        keyframe: flags & 0x80 != 0,
        duration: None,
        discard_padding: None,
        additions: None,
        lacing: (flags >> 1) & 0x03,
        cluster_at: 0,
        data_at: child.data_at.saturating_add(as_u64(header_len)),
        data_len: size.saturating_sub(as_u64(header_len)),
    })
}

/// A BlockGroup's Block header, and whether the group references another block; None if it has
/// no Block.
pub(crate) fn block_group<S: Source + ?Sized>(
    source: &S,
    child: &Header,
    cluster_timestamp: Option<u64>,
    limits: &Limits,
) -> Result<Option<Block>, Error> {
    let body = read_body(source, child, limits)?;
    let mut found = None;
    let mut references = false;
    let mut duration = None;
    let mut discard_padding = None;
    let mut additions = None;
    for c in children(&body, child.data_at) {
        let c = c?;
        match c.id {
            ids::BLOCK => found = Some(c),
            ids::REFERENCE_BLOCK => references = true,
            ids::BLOCK_DURATION => duration = Some(uint(c.body, c.at)?),
            ids::DISCARD_PADDING => discard_padding = Some(sint(c.body, c.at)?),
            ids::BLOCK_ADDITIONS => additions = Some((c.at, as_u64(c.body.len()))),
            _ => {}
        }
    }
    let Some(c) = found else {
        return Ok(None);
    };
    let (track, relative, flags, header_len) = block_header(c.body, c.at)?;
    Ok(Some(Block {
        track,
        timestamp: timestamp(cluster_timestamp, relative, c.at)?,
        keyframe: !references,
        duration,
        discard_padding,
        additions,
        lacing: (flags >> 1) & 0x03,
        cluster_at: 0,
        data_at: c.at.saturating_add(as_u64(header_len)),
        data_len: as_u64(c.body.len().saturating_sub(header_len)),
    }))
}

/// A block's track number, relative timestamp, flags, and the header's length (section 10.1).
fn block_header(data: &[u8], at: u64) -> Result<(u64, i16, u8, usize), Error> {
    let (track, width) = number(data, at)?;
    let rest = data.get(width..).unwrap_or_default();
    let [t0, t1, flags] = *rest.first_chunk::<3>().ok_or(Error::Truncated {
        at: at.saturating_add(as_u64(data.len())),
    })?;
    Ok((track, i16::from_be_bytes([t0, t1]), flags, width + 3))
}

/// A block's timestamp: its cluster's plus its own.
fn timestamp(cluster: Option<u64>, relative: i16, at: u64) -> Result<i64, Error> {
    let cluster = cluster.ok_or(Error::Invalid {
        at,
        what: "a block before its cluster's timestamp",
    })?;
    i64::try_from(cluster)
        .ok()
        .and_then(|c| c.checked_add(i64::from(relative)))
        .ok_or(Error::Invalid {
            at,
            what: "a block timestamp out of range",
        })
}

/// The frames in a block's data after its header, by its lacing (section 10.3): 0 none,
/// 1 Xiph, 2 fixed-size, 3 EBML.
pub(crate) fn frames(data: &[u8], lacing: u8, at: u64) -> Result<Vec<&[u8]>, Error> {
    if lacing == 0 {
        return Ok(vec![data]);
    }
    let (&count, rest) = data.split_first().ok_or(Error::Truncated { at })?;
    let count = usize::from(count) + 1;
    let (sizes, mut rest) = match lacing {
        1 => xiph_sizes(rest, count, at)?,
        2 => fixed_sizes(rest, count, at)?,
        _ => ebml_sizes(rest, count, at)?,
    };
    let mut out = Vec::with_capacity(count);
    for size in sizes {
        let (frame, after) = rest
            .split_at_checked(size)
            .ok_or(invalid(at, "laced frames larger than their block"))?;
        out.push(frame);
        rest = after;
    }
    out.push(rest);
    Ok(out)
}

/// The sizes of all but the last of `count` Xiph-laced frames: each a run of bytes added up,
/// ending at the first below 255 (section 10.3.2); and the data after them.
fn xiph_sizes(mut rest: &[u8], count: usize, at: u64) -> Result<(Vec<usize>, &[u8]), Error> {
    let mut sizes = Vec::with_capacity(count);
    for _ in 1..count {
        let mut size = 0usize;
        loop {
            let (&b, after) = rest.split_first().ok_or(Error::Truncated { at })?;
            rest = after;
            size = size.saturating_add(usize::from(b));
            if b != 255 {
                break;
            }
        }
        sizes.push(size);
    }
    Ok((sizes, rest))
}

/// The sizes of all but the last of `count` fixed-size frames, which share the data equally
/// (section 10.3.4).
fn fixed_sizes(rest: &[u8], count: usize, at: u64) -> Result<(Vec<usize>, &[u8]), Error> {
    if !rest.len().is_multiple_of(count) {
        return Err(invalid(
            at,
            "fixed-size lacing that doesn't divide its block",
        ));
    }
    Ok((vec![rest.len() / count; count - 1], rest))
}

/// The sizes of all but the last of `count` EBML-laced frames: the first as a number, each
/// next as a signed difference from the one before (section 10.3.3).
fn ebml_sizes(rest: &[u8], count: usize, at: u64) -> Result<(Vec<usize>, &[u8]), Error> {
    let (first, width) = number(rest, at)?;
    let mut rest = rest.get(width..).unwrap_or_default();
    let mut size = i64::try_from(first).map_err(|_| invalid(at, "a lace size out of range"))?;
    let mut sizes = vec![usize::try_from(size).unwrap_or(usize::MAX)];
    for _ in 2..count {
        let (raw, width) = number(rest, at)?;
        rest = rest.get(width..).unwrap_or_default();
        // The unsigned value less 2^(7n-1) - 1, for an n-byte number (table 37).
        let bias = (1i64 << (7 * width - 1)) - 1;
        let diff = i64::try_from(raw).unwrap_or(i64::MAX) - bias;
        size = size
            .checked_add(diff)
            .filter(|s| *s >= 0)
            .ok_or(invalid(at, "an EBML lace size below zero"))?;
        sizes.push(usize::try_from(size).unwrap_or(usize::MAX));
    }
    Ok((sizes, rest))
}

fn invalid(at: u64, what: &'static str) -> Error {
    Error::Invalid { at, what }
}

/// Whether `id` is a top-level element: one that ends a cluster of unknown size.
pub(crate) fn is_top_level(id: u32) -> bool {
    matches!(
        id,
        ids::CLUSTER
            | ids::CUES
            | ids::ATTACHMENTS
            | ids::CHAPTERS
            | ids::TAGS
            | ids::SEEK_HEAD
            | ids::INFO
            | ids::TRACKS
    )
}

#[cfg(test)]
pub(crate) mod tests;
