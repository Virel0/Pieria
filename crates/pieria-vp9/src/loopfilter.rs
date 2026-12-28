//! The loop filter process (8.8): each superblock's edges between prediction blocks and
//! transform blocks smoothed, vertical edges first, then horizontal ones, a plane at a time.

pub(crate) mod lines;

use lines::{Strength, filter};

use crate::grid::{Grid, Mi};
use crate::picture::{Picture, Plane, Sample};
use crate::tables::sizes as t;
use crate::tile::tokens::uv_tx_size;
use crate::util::{idx, pair};

/// `BLOCK_16X16`.
const BLOCK_16X16: usize = 6;

/// What the loop filter needs of a frame besides its blocks.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Frame<'a> {
    pub(crate) grid: &'a Grid,
    /// `loop_filter_sharpness`.
    pub(crate) sharpness: u8,
}

/// The adaptive filter strength process (8.8.4) for a block of level `lvl`.
fn strength(lvl: u8, sharpness: u8, bit_depth: u32) -> Strength {
    let lvl = i32::from(lvl);
    let shift = if sharpness > 4 {
        2
    } else {
        i32::from(sharpness > 0)
    };
    let limit = if sharpness > 0 {
        (lvl >> shift).clamp(1, 9 - i32::from(sharpness))
    } else {
        (lvl >> shift).max(1)
    };
    Strength {
        limit,
        blimit: 2 * (lvl + 2) + limit,
        thresh: lvl >> 4,
        bit_depth,
    }
}

/// An edge of a block of 8 by 8 samples of a plane: which pass it is filtered in, and where
/// it is.
#[derive(Debug, Clone, Copy)]
struct Edge {
    /// 0 for vertical edges, 1 for horizontal ones.
    pass: usize,
    /// `edge`: its place across the superblock, in steps of 4 samples of the plane.
    edge: usize,
    /// `x` and `y` of its first sample, in luma samples.
    x: usize,
    y: usize,
    /// How many of its 8 samples are on screen.
    len: usize,
}

/// The filter size an edge is filtered with at most (8.8.2, 8.8.3), none where it
/// isn't filtered.
fn filter_size(mi: &Mi, e: Edge, plane: usize, sub: [usize; 2], grid: &Grid) -> Option<u8> {
    let [sx, sy] = if plane > 0 { sub } else { [0, 0] };
    let size = usize::from(mi.size);
    let tx = if plane > 0 {
        uv_tx_size(size, mi.tx_size, sub)
    } else {
        mi.tx_size
    };
    let s = if e.pass == 0 { sx } else { sy };
    let sb_size = if s == 0 { size } else { size.max(BLOCK_16X16) };
    let block_edge = if e.pass == 0 {
        e.x.is_multiple_of(8 * idx(&t::NUM_8X8_BLOCKS_WIDE_LOOKUP, sb_size))
    } else {
        e.y.is_multiple_of(8 * idx(&t::NUM_8X8_BLOCKS_HIGH_LOOKUP, sb_size))
    };
    let tx_edge = e.edge.is_multiple_of(1 << tx);
    if !(block_edge || (tx_edge && (!mi.is_inter() || !mi.skip))) {
        return None;
    }
    let base = if tx == 0 && e.edge.is_multiple_of(8) {
        1
    } else {
        tx.min(2)
    };
    let at_end = (e.pass == 0 && sx == 1 && e.x >> 3 == grid.cols - 1)
        || (e.pass == 1 && sy == 1 && e.y >> 3 == grid.rows - 1);
    Some(if base == 2 && at_end { 1 } else { base })
}

/// Filters `len` lines across an edge: the first has `q0` at `at`, the samples of a line
/// are `step` apart, and the lines `next` apart.
fn filter_edge<T: Sample>(
    plane: &mut Plane<T>,
    at: usize,
    [step, next]: [usize; 2],
    len: usize,
    size: u8,
    k: Strength,
) {
    let reach = if size == 2 { 8 } else { 4 };
    for line in 0..len {
        let q0 = at + line * next;
        let mut s = [0i32; 16];
        for (i, slot) in s.iter_mut().enumerate().skip(8 - reach).take(2 * reach) {
            let Some(place) = (q0 + i * step).checked_sub(8 * step) else {
                return;
            };
            *slot = plane.data.get(place).copied().unwrap_or_default().get();
        }
        let changed = filter(&mut s, size, k);
        for (i, &value) in s.iter().enumerate().skip(8 - changed).take(2 * changed) {
            if let Some(slot) = plane.data.get_mut(q0 + i * step - 8 * step) {
                *slot = T::of(value);
            }
        }
    }
}

/// The superblock loop filter process (8.8.2) for both passes of `plane` of the superblock
/// at (`row`, `col`), in 8x8 blocks.
fn superblock<T: Sample>(
    f: Frame<'_>,
    picture: &mut Picture<T>,
    plane: usize,
    [row, col]: [usize; 2],
) {
    let sub = picture.sub;
    let bit_depth = picture.bit_depth;
    let [sx, sy] = if plane > 0 { sub } else { [0, 0] };
    let (rows, cols) = (f.grid.rows, f.grid.cols);
    let Some(samples) = picture.planes.get_mut(plane) else {
        return;
    };
    let stride = samples.stride;
    for pass in 0..2 {
        for cy in 0..8 >> sy {
            // The horizontal edges of a row of blocks go a line at a time.
            for half in 0..2 {
                for cx in 0..8 >> sx {
                    let (mi_row, mi_col) = (row + (cy << sy), col + (cx << sx));
                    let Some(mi) = f.grid.get(mi_row, mi_col) else {
                        continue;
                    };
                    if mi.level == 0 {
                        continue;
                    }
                    // In pass 0 the two edges of a block follow one another; in pass 1 the
                    // first edges of the row of blocks come before the second ones.
                    let halves = if pass == 0 { 0..2 } else { half..half + 1 };
                    if pass == 0 && half == 1 {
                        continue;
                    }
                    for e in halves {
                        let (ex, ey) = if pass == 0 { (e, 0) } else { (0, e) };
                        let x = mi_col * 8 + ex * (4 << sx);
                        let y = mi_row * 8 + ey * (4 << sy);
                        if x >= cols * 8 || y >= rows * 8 || pair(&[x, y], pass) == 0 {
                            continue;
                        }
                        // The samples along the edge that are on screen.
                        let len = if pass == 0 {
                            (rows * 8 - y).div_ceil(1 << sy).min(8)
                        } else {
                            (cols * 8 - x).div_ceil(1 << sx).min(8)
                        };
                        let edge = Edge {
                            pass,
                            edge: if pass == 0 { 2 * cx + e } else { 2 * cy + e },
                            x,
                            y,
                            len,
                        };
                        if pass == 1 && sx == 1 && cols % 2 == 1 && e == 1 && x + 8 >= cols * 8 {
                            continue;
                        }
                        let Some(size) = filter_size(mi, edge, plane, sub, f.grid) else {
                            continue;
                        };
                        let k = strength(mi.level, f.sharpness, bit_depth);
                        let at = (y >> sy) * stride + (x >> sx);
                        let steps = if pass == 0 { [1, stride] } else { [stride, 1] };
                        filter_edge(samples, at, steps, edge.len, size, k);
                    }
                }
            }
        }
    }
}

/// The loop filter process (8.8) over the rows of superblocks from `rows.0` to before
/// `rows.1`, in superblocks.
pub(crate) fn filter_rows<T: Sample>(f: Frame<'_>, picture: &mut Picture<T>, rows: (usize, usize)) {
    for row in (rows.0 * 8..(rows.1 * 8).min(f.grid.rows)).step_by(8) {
        for col in (0..f.grid.cols).step_by(8) {
            for plane in 0..3 {
                superblock(f, picture, plane, [row, col]);
            }
        }
    }
}
