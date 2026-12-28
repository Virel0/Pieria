//! The loop filter process (8.8): each superblock's edges between prediction blocks and
//! transform blocks smoothed, vertical edges first, then horizontal ones, a plane at a time.

pub(crate) mod lanes;
pub(crate) mod lines;

use lines::Strength;

use crate::grid::{Grid, Mi};
use crate::picture::{Picture, Plane, Sample};
use crate::simd::{self, Job, Lanes};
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

/// What the loop filter needs of a block of 8 by 8 samples of a plane, worked out once for
/// both passes over its superblock.
#[derive(Debug, Clone, Copy)]
struct Cell {
    /// The filter strength of its block's level.
    k: Strength,
    /// The transform size of the plane.
    tx: u8,
    /// Whether it has no edge within its 8 samples: no residual, or transforms of 8 by 8
    /// samples or more.
    whole: bool,
    /// Whether its block has a residual: its transforms' edges are filtered then.
    coded: bool,
    /// The low bits of `x` and of `y`, in luma samples, that are 0 at an edge of its block:
    /// the block's sizes are powers of two.
    masks: [usize; 2],
}

/// The [`Cell`] of each block of 8 by 8 samples of `plane` in a superblock that is
/// filtered.
type Info = [[Option<Cell>; 8]; 8];

fn info(f: Frame<'_>, cells: &Cells<'_>, plane: usize, sub: [usize; 2], bit_depth: u32) -> Info {
    let [sx, sy] = if plane > 0 { sub } else { [0, 0] };
    let mut info: Info = [[None; 8]; 8];
    for (cy, info) in info.iter_mut().enumerate().take(8 >> sy) {
        for (cx, info) in info.iter_mut().enumerate().take(8 >> sx) {
            let Some(mi) = row_of(cells, cy << sy).get(cx << sx).copied().flatten() else {
                continue;
            };
            let size = usize::from(mi.size);
            let tx = if plane > 0 {
                uv_tx_size(size, mi.tx_size, sub)
            } else {
                mi.tx_size
            };
            // In a plane of half the size a block's edges are those of 16 by 16 at least.
            let size_in = |s: usize| if s == 0 { size } else { size.max(BLOCK_16X16) };
            *info = Some(Cell {
                k: strength(mi.level, f.sharpness, bit_depth),
                tx,
                whole: mi.is_inter() && mi.skip || tx > 0,
                coded: !mi.is_inter() || !mi.skip,
                masks: [
                    8 * idx(&t::NUM_8X8_BLOCKS_WIDE_LOOKUP, size_in(sx)) - 1,
                    8 * idx(&t::NUM_8X8_BLOCKS_HIGH_LOOKUP, size_in(sy)) - 1,
                ],
            });
        }
    }
    info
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
}

/// The filter size an edge is filtered with at most (8.8.2, 8.8.3), none where it
/// isn't filtered. `sub` is the plane's subsampling.
#[inline(always)]
fn filter_size(cell: &Cell, e: Edge, [sx, sy]: [usize; 2], grid: &Grid) -> Option<u8> {
    let tx = cell.tx;
    let block_edge = pair(&[e.x, e.y], e.pass) & pair(&cell.masks, e.pass) == 0;
    let tx_edge = e.edge & ((1 << tx) - 1) == 0;
    if !(block_edge || (tx_edge && cell.coded)) {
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

/// Filters `len` lines, eight at most, across an edge with a filter of `SIZE` at most: the
/// first line has `q0` at `at`, the samples of a line are `step` apart, and the lines
/// `next` apart (one of the two is 1). Each size is compiled apart, so that the samples of
/// one stay in registers.
#[inline(always)]
fn filter_edge<T: Sample, V: Lanes, const SIZE: u8>(
    has: V::Has,
    plane: &mut Plane<T>,
    at: usize,
    [step, next]: [usize; 2],
    len: usize,
    k: Strength,
) {
    let reach = if SIZE == 2 { 8 } else { 4 };
    let Some(first) = at.checked_sub(reach * step) else {
        return;
    };
    let from = |data: &[T], place: usize| T::lanes::<V>(has, data.get(place..).unwrap_or_default());
    let mut v = [V::splat(has, 0); 16];
    if step > 1 {
        // A lane is eight samples of a row.
        for (j, lane) in v.iter_mut().skip(8 - reach).take(2 * reach).enumerate() {
            *lane = from(&plane.data, first + j * step);
        }
        let changed = lanes::filter(has, &mut v, SIZE, k);
        for (j, lane) in v.iter().enumerate().skip(8 - changed).take(2 * changed) {
            let to = plane.data.get_mut(first + (j + reach - 8) * step..);
            T::give(
                *lane,
                to.unwrap_or_default().get_mut(..len).unwrap_or_default(),
            );
        }
        return;
    }
    // A line is a row of samples: each eight rows of eight samples turn into eight lanes,
    // which are the middle ones where a line has four samples each side.
    let blocks = reach / 4;
    let skipped = 8 - reach;
    for block in 0..blocks {
        let rows: [usize; 8] = std::array::from_fn(|line| first + block * 8 + line * next);
        let turned = V::turned(rows.map(|place| from(&plane.data, place)));
        v.iter_mut()
            .skip(skipped + block * 8)
            .zip(turned)
            .for_each(|(to, lane)| *to = lane);
        if reach == 4 {
            break;
        }
    }
    if lanes::filter(has, &mut v, SIZE, k) == 0 {
        return;
    }
    for block in 0..blocks {
        let mut lanes = [V::splat(has, 0); 8];
        let held = v.iter().skip(skipped + block * 8);
        lanes
            .iter_mut()
            .zip(held)
            .for_each(|(to, lane)| *to = *lane);
        for (line, row) in V::turned(lanes).into_iter().enumerate().take(len) {
            let to = plane.data.get_mut(first + block * 8 + line * next..);
            T::give(row, to.unwrap_or_default());
        }
        if reach == 4 {
            break;
        }
    }
}

/// The blocks of a superblock that are filtered.
type Cells<'a> = [[Option<&'a Mi>; 8]; 8];

/// Row `r` of `cells`.
fn row_of<'c, 'a>(cells: &'c Cells<'a>, r: usize) -> &'c [Option<&'a Mi>] {
    cells.get(r).map_or(&[], |row| row.as_slice())
}

/// The superblock loop filter process (8.8.2) for both passes of `plane` of the superblock
/// at (`row`, `col`), in 8x8 blocks.
#[inline(always)]
fn superblock<T: Sample, V: Lanes>(
    (f, has): (Frame<'_>, V::Has),
    picture: &mut Picture<T>,
    plane: usize,
    [row, col]: [usize; 2],
    cells: &Cells<'_>,
) {
    let sub = picture.sub;
    let [sx, sy] = if plane > 0 { sub } else { [0, 0] };
    let (rows, cols) = (f.grid.rows, f.grid.cols);
    let info = info(f, cells, plane, sub, picture.bit_depth);
    let Some(samples) = picture.planes.get_mut(plane) else {
        return;
    };
    let stride = samples.stride;
    for pass in 0..2 {
        for (cy, info) in info.iter().enumerate().take(8 >> sy) {
            // The horizontal edges of a row of blocks go a line at a time; the vertical ones
            // a block at a time.
            for half in 0..1 + pass {
                for (cx, cell) in info.iter().enumerate().take(8 >> sx) {
                    // Nothing to filter, or no edge within the block's 8 samples.
                    let Some(cell) = cell.as_ref().filter(|cell| half == 0 || !cell.whole) else {
                        continue;
                    };
                    let (mi_row, mi_col) = (row + (cy << sy), col + (cx << sx));
                    // In pass 0 the two edges of a block follow one another; in pass 1 the
                    // first edges of the row of blocks come before the second ones.
                    let halves = if pass == 1 {
                        half..half + 1
                    } else if cell.whole {
                        0..1
                    } else {
                        0..2
                    };
                    for e in halves {
                        let (ex, ey) = if pass == 0 { (e, 0) } else { (0, e) };
                        let x = mi_col * 8 + ex * (4 << sx);
                        let y = mi_row * 8 + ey * (4 << sy);
                        if x >= cols * 8 || y >= rows * 8 || pair(&[x, y], pass) == 0 {
                            continue;
                        }
                        // The samples along the edge that are on screen.
                        let len = if pass == 0 {
                            ((rows * 8 - y + sy) >> sy).min(8)
                        } else {
                            ((cols * 8 - x + sx) >> sx).min(8)
                        };
                        let edge = Edge {
                            pass,
                            edge: if pass == 0 { 2 * cx + e } else { 2 * cy + e },
                            x,
                            y,
                        };
                        if pass == 1 && sx == 1 && cols % 2 == 1 && e == 1 && x + 8 >= cols * 8 {
                            continue;
                        }
                        let Some(size) = filter_size(cell, edge, [sx, sy], f.grid) else {
                            continue;
                        };
                        let Some(at) = samples.place(x >> sx, y >> sy) else {
                            continue;
                        };
                        let steps = if pass == 0 { [1, stride] } else { [stride, 1] };
                        let k = cell.k;
                        match size {
                            0 => filter_edge::<T, V, 0>(has, samples, at, steps, len, k),
                            1 => filter_edge::<T, V, 1>(has, samples, at, steps, len, k),
                            _ => filter_edge::<T, V, 2>(has, samples, at, steps, len, k),
                        }
                    }
                }
            }
        }
    }
}

/// The loop filter process (8.8) over rows of superblocks, as work on lanes.
struct Rows<'a, 'p, T> {
    f: Frame<'a>,
    picture: &'p mut Picture<T>,
    rows: (usize, usize),
}

impl<T: Sample> Job for Rows<'_, '_, T> {
    #[inline(always)]
    fn run<V: Lanes>(self, has: V::Has) {
        let Self { f, picture, rows } = self;
        for row in (rows.0 * 8..(rows.1 * 8).min(f.grid.rows)).step_by(8) {
            for col in (0..f.grid.cols).step_by(8) {
                let mut cells: Cells<'_> = [[None; 8]; 8];
                for (r, cells) in cells.iter_mut().enumerate() {
                    for (c, cell) in cells.iter_mut().enumerate() {
                        *cell = f.grid.get(row + r, col + c).filter(|mi| mi.level > 0);
                    }
                }
                if cells.as_flattened().iter().all(Option::is_none) {
                    continue;
                }
                for plane in 0..3 {
                    superblock::<T, V>((f, has), picture, plane, [row, col], &cells);
                }
            }
        }
    }
}

/// The loop filter process (8.8) over the rows of superblocks from `rows.0` to before
/// `rows.1`, in superblocks.
pub(crate) fn filter_rows<T: Sample>(f: Frame<'_>, picture: &mut Picture<T>, rows: (usize, usize)) {
    simd::run(Rows { f, picture, rows });
}
