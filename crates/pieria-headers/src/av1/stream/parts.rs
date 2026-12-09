//! The pieces of a stream a temporal unit is read with: a frame header's first fields, tile
//! groups added to a frame, redundant headers compared, and sequence headers compared.

use pieria_bits::BitReader;
use pieria_core::{Error, Limits};

use super::super::sequence::SequenceHeader;
use super::super::tile_group::parse_tile_group;
use super::Pending;

/// A sequence header without its operating points' decoder model parameters, which may change
/// within a coded video sequence.
pub(super) fn without_models(seq: &SequenceHeader) -> SequenceHeader {
    let mut s = seq.clone();
    for p in &mut s.operating_points {
        p.operating_parameters_info = None;
    }
    s
}

/// Adds the tiles of a tile group to the pending frame.
pub(super) fn add_tiles(
    pending: &mut Pending,
    payload: &[u8],
    offset: usize,
    frame_obu: bool,
    limits: &Limits,
) -> Result<(), Error> {
    let h = &pending.frame.header;
    let group = parse_tile_group(payload, offset, h, pending.next_tile, frame_obu, limits)?;
    pending.next_tile = group.tg_end.saturating_add(1);
    limits.elements(
        u64::try_from(pending.frame.tiles.len() + group.tiles.len()).unwrap_or(u64::MAX),
        0,
    )?;
    pending.frame.tiles.extend(group.tiles);
    Ok(())
}

/// The first fields of a frame header, read before deciding whether to read it.
pub(super) struct Start {
    /// `frame_to_show_map_idx`, for `show_existing_frame`.
    pub(super) existing: Option<u8>,
    /// Whether it is a key frame (for `show_existing_frame`, not known yet).
    pub(super) key: bool,
    /// Whether it shows a frame: `show_frame`, or `show_existing_frame`.
    pub(super) shown: bool,
}

/// Reads a frame header's first fields.
pub(super) fn peek(payload: &[u8], seq: &SequenceHeader) -> Result<Start, Error> {
    if seq.reduced_still_picture_header {
        return Ok(Start {
            existing: None,
            key: true,
            shown: true,
        });
    }
    let mut r = BitReader::new(payload);
    if r.read_bit()? {
        let idx = u8::try_from(r.read_bits(3)?).unwrap_or(0);
        return Ok(Start {
            existing: Some(idx),
            key: false,
            shown: true,
        });
    }
    let key = r.read_bits(2)? == 0;
    Ok(Start {
        existing: None,
        key,
        shown: r.read_bit()?,
    })
}

/// Whether the first `bits` bits of two payloads are the same.
pub(super) fn same_bits(a: &[u8], b: &[u8], bits: u64) -> bool {
    let whole = usize::try_from(bits / 8).unwrap_or(usize::MAX);
    let rest = u32::try_from(bits % 8).unwrap_or(0);
    let (Some(x), Some(y)) = (a.get(..whole), b.get(..whole)) else {
        return false;
    };
    if x != y {
        return false;
    }
    if rest == 0 {
        return true;
    }
    let mask = 0xFFu8 << (8 - rest);
    match (a.get(whole), b.get(whole)) {
        (Some(p), Some(q)) => p & mask == q & mask,
        _ => false,
    }
}
