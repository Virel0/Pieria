//! Tiles: how a frame is split (`tile_info( )`, 5.9.15), how its tiles are grouped into tile
//! group OBUs (5.11.1), and which tile's CDFs the next frame starts from
//! (`context_update_tile_id`).
//!
//! Each tile is coded on its own: its blocks see no block of another tile (`is_inside`), its
//! symbols start from the frame's CDFs and its above contexts and loop restoration references
//! start afresh. The in-loop filters run over the whole frame, across tile edges.

use pieria_core::Error;

use crate::bits::{BitWriter, le};
use crate::frame::{SB4, TileRect};

/// `MAX_TILE_WIDTH` in 64 × 64 superblocks.
const MAX_TILE_WIDTH_SB: u32 = 4096 >> 6;
/// `MAX_TILE_AREA` in 64 × 64 superblocks.
const MAX_TILE_AREA_SB: u32 = (4096 * 2304) >> 12;
/// `MAX_TILE_COLS` and `MAX_TILE_ROWS`.
const MAX_TILES_ACROSS: u32 = 64;

/// How the tiles of a frame are spaced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Spacing {
    /// `uniform_tile_spacing_flag` 1: about `2^columns_log2` columns of tiles of equal width
    /// and `2^rows_log2` rows of equal height, in whole superblocks, as 5.9.15 divides them
    /// (fewer where the frame has fewer superblocks). Each is held between what the frame
    /// needs (a tile is at most 4096 samples wide and 4096 × 2304 in area) and what it allows
    /// (a superblock a tile, 64 tiles across and down).
    Uniform {
        /// `TileColsLog2` asked for.
        columns_log2: u8,
        /// `TileRowsLog2` asked for.
        rows_log2: u8,
    },
    /// `uniform_tile_spacing_flag` 0: the width of each column of tiles and the height of each
    /// row, in 64 × 64 superblocks, adding up to the frame's (partial superblocks at its right
    /// and bottom edges counted whole). Refused unless each tile is at most 64 superblocks wide,
    /// no row is taller than 5.9.15 allows (`maxTileHeightSb`), no tile holds more than 2304
    /// superblocks, and there are at most 64 columns and 64 rows.
    Sizes {
        /// `width_in_sbs_minus_1 + 1` of each column, left to right.
        columns: Vec<u32>,
        /// `height_in_sbs_minus_1 + 1` of each row, top to bottom.
        rows: Vec<u32>,
    },
}

/// How frames are split into tiles, how the tiles are grouped into OBUs, and whether each
/// frame's adapted CDFs carry to the next. [`Tiling::default`] is one tile in one group, with
/// nothing carried, as earlier versions coded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tiling {
    /// The tiles' sizes.
    pub spacing: Spacing,
    /// How many tile groups each frame's tiles are shared among, in tile order, each as equal
    /// in count as can be: 1 puts them all in the frame OBU, more makes a frame header OBU and
    /// a tile group OBU per group. Held between 1 and the number of tiles.
    pub groups: u32,
    /// Whether each inter frame starts from the CDFs a tile of the frame before ended with
    /// (`disable_frame_end_update_cdf` 0, and `primary_ref_frame` naming the frame before)
    /// rather than the defaults: the tile of most bytes, as `context_update_tile_id`.
    /// Only [`crate::Gop`] carries them; [`crate::Encoder::encode_inter`] starts from the
    /// defaults.
    pub carry_cdfs: bool,
}

impl Default for Tiling {
    fn default() -> Self {
        Self::uniform(0, 0)
    }
}

impl Tiling {
    /// About `2^columns_log2` × `2^rows_log2` tiles of equal size, in one group, carrying
    /// nothing.
    pub fn uniform(columns_log2: u8, rows_log2: u8) -> Self {
        Self {
            spacing: Spacing::Uniform {
                columns_log2,
                rows_log2,
            },
            groups: 1,
            carry_cdfs: false,
        }
    }
}

/// `tile_log2( blkSize, target )` (5.9.16).
pub(crate) fn tile_log2(block: u32, target: u32) -> u32 {
    let mut k = 0;
    while (u64::from(block) << k) < u64::from(target) {
        k += 1;
    }
    k
}

/// What `tile_info( )` derives from a frame's size before reading anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TileLimits {
    pub(crate) sb_cols: u32,
    pub(crate) sb_rows: u32,
    pub(crate) min_log2_tile_cols: u32,
    pub(crate) max_log2_tile_cols: u32,
    pub(crate) max_log2_tile_rows: u32,
    pub(crate) min_log2_tiles: u32,
}

impl TileLimits {
    /// The limits for a frame of `width` × `height` with 64 × 64 superblocks.
    pub(crate) fn new(width: u32, height: u32) -> Self {
        let mi_cols = 2 * width.div_ceil(8);
        let mi_rows = 2 * height.div_ceil(8);
        let sb_cols = (mi_cols + 15) >> 4;
        let sb_rows = (mi_rows + 15) >> 4;
        let min_log2_tile_cols = tile_log2(MAX_TILE_WIDTH_SB, sb_cols);
        Self {
            sb_cols,
            sb_rows,
            min_log2_tile_cols,
            max_log2_tile_cols: tile_log2(1, sb_cols.min(MAX_TILES_ACROSS)),
            max_log2_tile_rows: tile_log2(1, sb_rows.min(MAX_TILES_ACROSS)),
            min_log2_tiles: min_log2_tile_cols
                .max(tile_log2(MAX_TILE_AREA_SB, sb_rows.saturating_mul(sb_cols))),
        }
    }

    /// `maxTileHeightSb` of non-uniform spacing whose widest column is `widest` superblocks.
    fn max_tile_height(&self, widest: u32) -> u32 {
        let all = self.sb_rows * self.sb_cols;
        let area = if self.min_log2_tiles > 0 {
            all >> (self.min_log2_tiles + 1)
        } else {
            all
        };
        (area / widest.max(1)).max(1)
    }
}

/// A [`Tiling`] resolved for one frame size: where each tile starts and how the header codes
/// it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Layout {
    limits: TileLimits,
    uniform: bool,
    /// `TileColsLog2` and `TileRowsLog2`.
    cols_log2: u32,
    rows_log2: u32,
    /// `MiColStarts` and `MiRowStarts`, each ending with `MiCols` or `MiRows`.
    col_starts: Vec<usize>,
    row_starts: Vec<usize>,
    /// The first and last tile of each tile group.
    groups: Vec<(usize, usize)>,
    /// Whether CDFs carry from frame to frame.
    pub(crate) carry: bool,
}

/// The refusal of a tiling the frame can't take.
const BAD_TILING: Error = Error::Invalid {
    at: 0,
    what: "AV1 encoder tiling",
};

/// `MiColStarts` (or `MiRowStarts`) of tiles `size` superblocks each, up to `sbs` superblocks
/// and `mi` 4 × 4 blocks.
fn starts(sizes: impl Iterator<Item = u32>, sbs: u32, mi: usize) -> Vec<usize> {
    let mut out = Vec::new();
    let mut start = 0;
    for size in sizes {
        if start >= sbs {
            break;
        }
        out.push(start as usize * SB4);
        start += size;
    }
    out.push(mi);
    out
}

impl Layout {
    /// The layout of `tiling` for frames of `width` × `height`; refused where the frame can't
    /// be split that way.
    pub(crate) fn new(width: u32, height: u32, tiling: &Tiling) -> Result<Self, Error> {
        let l = TileLimits::new(width, height);
        let (mi_cols, mi_rows) = (
            2 * width.div_ceil(8) as usize,
            2 * height.div_ceil(8) as usize,
        );
        let (uniform, cols_log2, rows_log2, col_starts, row_starts) = match &tiling.spacing {
            Spacing::Uniform {
                columns_log2,
                rows_log2,
            } => {
                let cols_log2 =
                    u32::from(*columns_log2).clamp(l.min_log2_tile_cols, l.max_log2_tile_cols);
                let min_rows = l.min_log2_tiles.saturating_sub(cols_log2);
                let rows_log2 = u32::from(*rows_log2).clamp(min_rows, l.max_log2_tile_rows);
                let width_sb = (l.sb_cols + (1 << cols_log2) - 1) >> cols_log2;
                let height_sb = (l.sb_rows + (1 << rows_log2) - 1) >> rows_log2;
                if width_sb * height_sb > MAX_TILE_AREA_SB {
                    return Err(BAD_TILING);
                }
                let cols = starts(std::iter::repeat(width_sb), l.sb_cols, mi_cols);
                let rows = starts(std::iter::repeat(height_sb), l.sb_rows, mi_rows);
                (true, cols_log2, rows_log2, cols, rows)
            }
            Spacing::Sizes { columns, rows } => {
                let widest = columns.iter().copied().max().unwrap_or(0);
                let tallest = rows.iter().copied().max().unwrap_or(0);
                let fits = |sizes: &[u32], total: u32, most: u32| {
                    sizes.iter().all(|&s| (1..=most).contains(&s))
                        && sizes.iter().map(|&s| u64::from(s)).sum::<u64>() == u64::from(total)
                        && sizes.len() <= MAX_TILES_ACROSS as usize
                };
                if !fits(columns, l.sb_cols, MAX_TILE_WIDTH_SB)
                    || !fits(rows, l.sb_rows, l.max_tile_height(widest))
                    || widest * tallest > MAX_TILE_AREA_SB
                {
                    return Err(BAD_TILING);
                }
                let cols = starts(columns.iter().copied(), l.sb_cols, mi_cols);
                let row_starts = starts(rows.iter().copied(), l.sb_rows, mi_rows);
                let cols_log2 = tile_log2(1, columns.len() as u32);
                let rows_log2 = tile_log2(1, rows.len() as u32);
                (false, cols_log2, rows_log2, cols, row_starts)
            }
        };
        let count = (col_starts.len() - 1) * (row_starts.len() - 1);
        let groups = (tiling.groups as usize).clamp(1, count);
        let groups = (0..groups)
            .map(|g| (g * count / groups, (g + 1) * count / groups - 1))
            .collect();
        Ok(Self {
            limits: l,
            uniform,
            cols_log2,
            rows_log2,
            col_starts,
            row_starts,
            groups,
            carry: tiling.carry_cdfs,
        })
    }

    /// `TileCols`.
    pub(crate) fn cols(&self) -> usize {
        self.col_starts.len() - 1
    }

    /// `TileCols * TileRows`.
    pub(crate) fn count(&self) -> usize {
        self.cols() * (self.row_starts.len() - 1)
    }

    /// The bounds of tile `n`, in tile order.
    pub(crate) fn rect(&self, n: usize) -> TileRect {
        let cols = self.cols().max(1);
        let (row, col) = (n / cols, n % cols);
        let at = |starts: &[usize], i: usize| starts.get(i).copied().unwrap_or(0);
        TileRect {
            row_start: at(&self.row_starts, row),
            row_end: at(&self.row_starts, row + 1),
            col_start: at(&self.col_starts, col),
            col_end: at(&self.col_starts, col + 1),
        }
    }

    /// The first and last tile of each tile group.
    pub(crate) fn groups(&self) -> &[(usize, usize)] {
        &self.groups
    }

    /// `TileColsLog2 + TileRowsLog2`: the bits of `context_update_tile_id`, `tg_start` and
    /// `tg_end`.
    pub(crate) fn tile_bits(&self) -> u32 {
        self.cols_log2 + self.rows_log2
    }

    /// Whether every tile is at least 8 samples wide and tall inside the frame of `width` ×
    /// `height` (`CroppedTileWidth` and `CroppedTileHeight`, Annex A).
    pub(crate) fn cropped_tiles_fit(&self, width: u32, height: u32) -> bool {
        let fit = |starts: &[usize], size: u32| {
            starts
                .iter()
                .rev()
                .nth(1)
                .is_none_or(|&last| size as usize >= last * 4 + 8)
        };
        fit(&self.col_starts, width) && fit(&self.row_starts, height)
    }

    /// `tile_info( )` for this layout, with `context_update_tile_id` and `TileSizeBytes`
    /// where there is more than one tile.
    pub(crate) fn write(
        &self,
        w: &mut BitWriter,
        context_update_tile_id: usize,
        size_bytes: usize,
    ) {
        w.flag(self.uniform); // uniform_tile_spacing_flag
        if self.uniform {
            self.write_uniform(w);
        } else {
            self.write_sizes(w);
        }
        if self.tile_bits() > 0 {
            w.f(self.tile_bits(), context_update_tile_id as u32);
            w.f(2, size_bytes.saturating_sub(1) as u32); // tile_size_bytes_minus_1
        }
    }

    /// `increment_tile_cols_log2` and `increment_tile_rows_log2`, each 1 until the log2 is
    /// reached, then 0 unless it is the most the frame allows.
    fn write_uniform(&self, w: &mut BitWriter) {
        let l = &self.limits;
        let min_log2_tile_rows = l.min_log2_tiles.saturating_sub(self.cols_log2);
        for (from, to, log2) in [
            (l.min_log2_tile_cols, l.max_log2_tile_cols, self.cols_log2),
            (min_log2_tile_rows, l.max_log2_tile_rows, self.rows_log2),
        ] {
            for k in from..to {
                w.flag(k < log2);
                if k >= log2 {
                    break;
                }
            }
        }
    }

    /// `width_in_sbs_minus_1` of each column, then `height_in_sbs_minus_1` of each row.
    fn write_sizes(&self, w: &mut BitWriter) {
        let l = &self.limits;
        let sizes = |starts: &[usize]| -> Vec<u32> {
            starts
                .windows(2)
                .filter_map(|p| match p {
                    [a, b] => Some((b - a).div_ceil(SB4) as u32),
                    _ => None,
                })
                .collect()
        };
        let columns = sizes(&self.col_starts);
        let most_height = l.max_tile_height(columns.iter().copied().max().unwrap_or(1));
        for (sizes, total, most) in [
            (columns, l.sb_cols, MAX_TILE_WIDTH_SB),
            (sizes(&self.row_starts), l.sb_rows, most_height),
        ] {
            let mut start = 0;
            for size in sizes {
                w.ns((total - start).min(most), size - 1);
                start += size;
            }
        }
    }
}

/// `TileSizeBytes` for `tiles` grouped as `layout` says: the fewest bytes, 1 to 4, that hold
/// `tile_size_minus_1` of every tile but the last of each group; none past 4.
pub(crate) fn size_bytes(layout: &Layout, tiles: &[Vec<u8>]) -> Option<usize> {
    let largest = layout
        .groups()
        .iter()
        .flat_map(|&(first, last)| tiles.get(first..last).unwrap_or(&[]))
        .map(|t| t.len().saturating_sub(1) as u64)
        .max()
        .unwrap_or(0);
    (1..=4).find(|&n| largest < 1 << (8 * n))
}

/// A tile group's payload (`tile_group_obu( )`, 5.11.1) holding tiles `first` to `last` of
/// `tiles`, their sizes in `size_bytes` bytes each but the last's, after the start and end of
/// the group if the frame's tiles are in more than one group.
pub(crate) fn tile_group(
    layout: &Layout,
    (first, last): (usize, usize),
    tiles: &[Vec<u8>],
    size_bytes: usize,
    out: &mut Vec<u8>,
) {
    if layout.count() > 1 {
        let mut w = BitWriter::new();
        let separate = layout.groups().len() > 1;
        w.flag(separate); // tile_start_and_end_present_flag
        if separate {
            w.f(layout.tile_bits(), first as u32); // tg_start
            w.f(layout.tile_bits(), last as u32); // tg_end
        }
        w.byte_alignment();
        out.extend_from_slice(&w.into_bytes());
    }
    for (n, tile) in tiles.iter().enumerate().take(last + 1).skip(first) {
        if n < last {
            le(size_bytes, tile.len().saturating_sub(1) as u64, out); // tile_size_minus_1
        }
        out.extend_from_slice(tile);
    }
}

#[cfg(test)]
mod tests;
