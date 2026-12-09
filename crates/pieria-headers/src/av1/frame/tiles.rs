//! `tile_info( )` (AV1 specification 5.9.15 and 6.8.14): how a frame is cut into tiles.

use pieria_bits::BitReader;
use pieria_core::Error;

use super::super::bits::{f8, f16, ns};
use super::super::sequence::SequenceHeader;
use super::FrameHeader;
use crate::invalid;

/// `MAX_TILE_WIDTH`, in luma samples.
const MAX_TILE_WIDTH: u32 = 4096;
/// `MAX_TILE_AREA`, in luma samples.
const MAX_TILE_AREA: u32 = 4096 * 2304;
/// `MAX_TILE_COLS` and `MAX_TILE_ROWS`.
pub const MAX_TILES_ACROSS: usize = 64;

/// The tiles of a frame, as `StdVideoAV1TileInfo` takes them: starts in 4x4 blocks, and every
/// tile's size in superblocks, worked out for uniform spacing too.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TileInfo {
    /// `uniform_tile_spacing_flag`.
    pub uniform_tile_spacing_flag: bool,
    /// `TileColsLog2`.
    pub tile_cols_log2: u8,
    /// `TileRowsLog2`.
    pub tile_rows_log2: u8,
    /// `TileCols`, 1 to 64.
    pub tile_cols: u16,
    /// `TileRows`, 1 to 64.
    pub tile_rows: u16,
    /// `MiColStarts`: each tile column's first 4x4 block column, then `MiCols`.
    pub mi_col_starts: Vec<u32>,
    /// `MiRowStarts`: each tile row's first 4x4 block row, then `MiRows`.
    pub mi_row_starts: Vec<u32>,
    /// `width_in_sbs_minus_1` of each tile column.
    pub width_in_sbs_minus_1: Vec<u16>,
    /// `height_in_sbs_minus_1` of each tile row.
    pub height_in_sbs_minus_1: Vec<u16>,
    /// `context_update_tile_id`.
    pub context_update_tile_id: u16,
    /// `tile_size_bytes_minus_1`, 0 for a single tile, which sends no sizes.
    pub tile_size_bytes_minus_1: u8,
}

impl TileInfo {
    /// `NumTiles`.
    pub fn num_tiles(&self) -> u32 {
        u32::from(self.tile_cols) * u32::from(self.tile_rows)
    }
}

/// The superblock grid `tile_info( )` works in.
struct Grid {
    sb_cols: u32,
    sb_rows: u32,
    sb_shift: u32,
    max_tile_width_sb: u32,
    max_tile_area_sb: u32,
    min_log2_tile_cols: u32,
    min_log2_tiles: u32,
}

/// Reads `tile_info( )`.
pub(super) fn read(
    r: &mut BitReader<'_>,
    h: &mut FrameHeader,
    seq: &SequenceHeader,
) -> Result<(), Error> {
    let (mi_cols, mi_rows) = (h.size.mi_cols, h.size.mi_rows);
    let sb_shift = if seq.use_128x128_superblock { 5 } else { 4 };
    let sb_cols = (mi_cols + (1 << sb_shift) - 1) >> sb_shift;
    let sb_rows = (mi_rows + (1 << sb_shift) - 1) >> sb_shift;
    let sb_size = sb_shift + 2;
    let max_tile_width_sb = MAX_TILE_WIDTH >> sb_size;
    let max_tile_area_sb = MAX_TILE_AREA >> (2 * sb_size);
    let min_log2_tile_cols = tile_log2(max_tile_width_sb, sb_cols);
    let g = Grid {
        sb_cols,
        sb_rows,
        sb_shift,
        max_tile_width_sb,
        max_tile_area_sb,
        min_log2_tile_cols,
        min_log2_tiles: min_log2_tile_cols
            .max(tile_log2(max_tile_area_sb, sb_rows.saturating_mul(sb_cols))),
    };
    let t = &mut h.tile_info;
    t.uniform_tile_spacing_flag = r.read_bit()?;
    if t.uniform_tile_spacing_flag {
        uniform(r, t, &g, mi_cols, mi_rows)?;
    } else {
        explicit(r, t, &g, mi_cols, mi_rows)?;
    }
    let bits = u32::from(t.tile_cols_log2) + u32::from(t.tile_rows_log2);
    if bits > 0 {
        t.context_update_tile_id = f16(r, bits)?;
        if u32::from(t.context_update_tile_id) >= t.num_tiles() {
            return Err(invalid("a context_update_tile_id past the last tile"));
        }
        t.tile_size_bytes_minus_1 = f8(r, 2)?;
    }
    Ok(())
}

/// Uniformly spaced tiles: their counts as powers of two.
fn uniform(
    r: &mut BitReader<'_>,
    t: &mut TileInfo,
    g: &Grid,
    mi_cols: u32,
    mi_rows: u32,
) -> Result<(), Error> {
    let max_log2_cols = tile_log2(1, g.sb_cols.min(64));
    let max_log2_rows = tile_log2(1, g.sb_rows.min(64));
    let cols_log2 = increments(r, g.min_log2_tile_cols, max_log2_cols)?;
    let width_sb = (g.sb_cols + (1 << cols_log2) - 1) >> cols_log2;
    let min_log2_rows = g.min_log2_tiles.saturating_sub(cols_log2);
    let rows_log2 = increments(r, min_log2_rows, max_log2_rows)?;
    let height_sb = (g.sb_rows + (1 << rows_log2) - 1) >> rows_log2;
    if width_sb > g.max_tile_width_sb || width_sb * height_sb > g.max_tile_area_sb {
        return Err(invalid("tiles larger than AV1 allows"));
    }
    t.tile_cols_log2 = u8::try_from(cols_log2).unwrap_or(u8::MAX);
    t.tile_rows_log2 = u8::try_from(rows_log2).unwrap_or(u8::MAX);
    (t.mi_col_starts, t.width_in_sbs_minus_1) = even(g.sb_cols, width_sb, g.sb_shift, mi_cols);
    (t.mi_row_starts, t.height_in_sbs_minus_1) = even(g.sb_rows, height_sb, g.sb_shift, mi_rows);
    t.tile_cols = count(&t.width_in_sbs_minus_1)?;
    t.tile_rows = count(&t.height_in_sbs_minus_1)?;
    Ok(())
}

/// A log2 count from `min`, raised by `increment_tile_*_log2` flags up to `max`.
fn increments(r: &mut BitReader<'_>, min: u32, max: u32) -> Result<u32, Error> {
    let mut log2 = min;
    while log2 < max && r.read_bit()? {
        log2 += 1;
    }
    Ok(log2)
}

/// The starts and sizes of tiles `size` superblocks each across `sbs` superblocks.
fn even(sbs: u32, size: u32, sb_shift: u32, mi_end: u32) -> (Vec<u32>, Vec<u16>) {
    let mut starts = Vec::new();
    let mut sizes = Vec::new();
    let mut start = 0;
    while start < sbs && size > 0 {
        starts.push(start << sb_shift);
        let n = size.min(sbs - start);
        sizes.push(u16::try_from(n - 1).unwrap_or(u16::MAX));
        start += size;
    }
    starts.push(mi_end);
    (starts, sizes)
}

/// Tiles of sizes the header gives one by one.
fn explicit(
    r: &mut BitReader<'_>,
    t: &mut TileInfo,
    g: &Grid,
    mi_cols: u32,
    mi_rows: u32,
) -> Result<(), Error> {
    let (starts, sizes, widest) = sized(r, g.sb_cols, g.max_tile_width_sb, g.sb_shift)?;
    (t.mi_col_starts, t.width_in_sbs_minus_1) = (starts, sizes);
    t.mi_col_starts.push(mi_cols);
    t.tile_cols = count(&t.width_in_sbs_minus_1)?;
    t.tile_cols_log2 = log2_u8(u32::from(t.tile_cols));
    let area = g.sb_rows.saturating_mul(g.sb_cols);
    let max_area = if g.min_log2_tiles > 0 {
        area >> (g.min_log2_tiles + 1)
    } else {
        area
    };
    let max_height = (max_area / widest.max(1)).max(1);
    let (starts, sizes, _) = sized(r, g.sb_rows, max_height, g.sb_shift)?;
    (t.mi_row_starts, t.height_in_sbs_minus_1) = (starts, sizes);
    t.mi_row_starts.push(mi_rows);
    t.tile_rows = count(&t.height_in_sbs_minus_1)?;
    t.tile_rows_log2 = log2_u8(u32::from(t.tile_rows));
    Ok(())
}

/// Tiles across `sbs` superblocks, each `ns(maxSize)` coded and at most `max` wide: their
/// starts in 4x4 blocks, sizes, and the largest size.
fn sized(
    r: &mut BitReader<'_>,
    sbs: u32,
    max: u32,
    sb_shift: u32,
) -> Result<(Vec<u32>, Vec<u16>, u32), Error> {
    let (mut starts, mut sizes) = (Vec::new(), Vec::new());
    let (mut start, mut largest) = (0u32, 0u32);
    while start < sbs {
        if sizes.len() == MAX_TILES_ACROSS {
            return Err(invalid("more than 64 tiles across or down"));
        }
        starts.push(start << sb_shift);
        let size = ns(r, max.min(sbs - start))? + 1;
        sizes.push(u16::try_from(size - 1).unwrap_or(u16::MAX));
        largest = largest.max(size);
        start += size;
    }
    Ok((starts, sizes, largest))
}

/// How many tiles a list of sizes makes, at most 64 (`MAX_TILE_COLS`, `MAX_TILE_ROWS`).
fn count(sizes: &[u16]) -> Result<u16, Error> {
    u16::try_from(sizes.len())
        .ok()
        .filter(|&n| (1..=64).contains(&n))
        .ok_or(invalid("more than 64 tiles across or down"))
}

/// `tile_log2( blkSize, target )`: the least k with `blkSize << k` at least `target`.
fn tile_log2(blk_size: u32, target: u32) -> u32 {
    let mut k = 0;
    while (u64::from(blk_size) << k) < u64::from(target) && k < 32 {
        k += 1;
    }
    k
}

/// `tile_log2( 1, n )` as a byte.
fn log2_u8(n: u32) -> u8 {
    u8::try_from(tile_log2(1, n)).unwrap_or(u8::MAX)
}
