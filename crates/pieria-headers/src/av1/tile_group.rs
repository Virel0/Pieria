//! Tile group OBUs, and the tile group in a frame OBU (AV1 specification 5.11.1 and 6.10.1):
//! where each tile's data lies, as Vulkan Video's `VkVideoDecodeAV1PictureInfoKHR` takes it.

use pieria_bits::BitReader;
use pieria_core::{Error, Limits};

use super::bits::{f16, le};
use super::frame::FrameHeader;
use crate::invalid;

/// The header of a tile group, and its tiles.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TileGroup {
    /// `tile_start_and_end_present_flag`.
    pub tile_start_and_end_present_flag: bool,
    /// `tg_start`: the first tile's number, in raster order.
    pub tg_start: u16,
    /// `tg_end`: the last tile's number.
    pub tg_end: u16,
    /// Its tiles, from `tg_start` to `tg_end`.
    pub tiles: Vec<Tile>,
}

/// Where one tile's coded data lies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tile {
    /// Where the data starts, in bytes from the start of the data the OBU was split from: after
    /// `tile_size_minus_1`, if there is one.
    pub offset: usize,
    /// Its length in bytes: `tile_size_minus_1` + 1, or what is left for the last tile.
    pub size: usize,
}

/// Reads the tile group in `payload`, which starts `offset` bytes into the data the OBU was
/// split from, for the frame `h` describes, its tiles numbered on from `next_tile` (`TileNum`).
/// `frame_obu` says whether it is a frame OBU's, which must cover the whole frame. Refused: a
/// group that doesn't start at `next_tile`, ends past the frame's last tile or before its
/// start, or has tiles of no data or past its end; more tiles than `limits` allows.
pub fn parse_tile_group(
    payload: &[u8],
    offset: usize,
    h: &FrameHeader,
    next_tile: u16,
    frame_obu: bool,
    limits: &Limits,
) -> Result<TileGroup, Error> {
    let t = &h.tile_info;
    let num_tiles = t.num_tiles();
    let mut r = BitReader::new(payload);
    let mut g = TileGroup {
        tg_end: u16::try_from(num_tiles.saturating_sub(1)).unwrap_or(u16::MAX),
        ..TileGroup::default()
    };
    if num_tiles > 1 {
        g.tile_start_and_end_present_flag = r.read_bit()?;
    }
    if g.tile_start_and_end_present_flag {
        if frame_obu {
            return Err(invalid(
                "a frame OBU's tile group with its own start and end",
            ));
        }
        let bits = u32::from(t.tile_cols_log2) + u32::from(t.tile_rows_log2);
        g.tg_start = f16(&mut r, bits)?;
        g.tg_end = f16(&mut r, bits)?;
    }
    if g.tg_start != next_tile || g.tg_end < g.tg_start || u32::from(g.tg_end) >= num_tiles {
        return Err(invalid(
            "a tile group out of order or past the frame's tiles",
        ));
    }
    r.align_to_byte();
    limits.elements(u64::from(g.tg_end - g.tg_start) + 1, 0)?;
    let mut at = usize::try_from(r.position() / 8).unwrap_or(usize::MAX);
    let size_bytes = u32::from(t.tile_size_bytes_minus_1) + 1;
    for number in g.tg_start..=g.tg_end {
        let left = payload.len().saturating_sub(at);
        let size = if number == g.tg_end {
            left
        } else {
            let mut r = BitReader::new(payload.get(at..).unwrap_or_default());
            let size = usize::try_from(le(&mut r, size_bytes)?).unwrap_or(usize::MAX);
            at += usize::try_from(size_bytes).unwrap_or(4);
            size.saturating_add(1)
        };
        if size == 0 || size > payload.len().saturating_sub(at) {
            return Err(Error::Truncated {
                at: u64::try_from(offset + at).unwrap_or(u64::MAX),
            });
        }
        g.tiles.push(Tile {
            offset: offset + at,
            size,
        });
        at += size;
    }
    Ok(g)
}
