//! The loop filter process (8.8): each superblock's edges between prediction blocks and
//! transform blocks smoothed, vertical edges first, then horizontal ones, a plane at a time.

pub(crate) mod bytes;
pub(crate) mod lanes;
pub(crate) mod lines;

use bytes::{Side, Strength};

use crate::grid::{Grid, Mi};
use crate::picture::{Picture, Plane, Sample};
use crate::simd::{self, Job, Lanes};
use crate::tables::sizes as t;
use crate::tile::tokens::uv_tx_size;
use crate::util::{at, idx, pair, put};

/// `BLOCK_16X16`.
const BLOCK_16X16: usize = 6;

/// What the loop filter needs of a frame besides its blocks.
#[derive(Debug, Clone)]
pub(crate) struct Frame<'a> {
    pub(crate) grid: &'a Grid,
    strengths: Strengths,
}

impl<'a> Frame<'a> {
    /// The frame of `grid`, of `loop_filter_sharpness` `sharpness`.
    pub(crate) fn new(grid: &'a Grid, sharpness: u8) -> Self {
        let mut strengths = [Strength::default(); 64];
        for (level, slot) in (0..).zip(&mut strengths) {
            *slot = strength(level, sharpness);
        }
        Self { grid, strengths }
    }
}

/// The adaptive filter strength process (8.8.4) for a block of level `lvl`, of samples of 8
/// bits; for others it is scaled where it is used.
fn strength(lvl: u8, sharpness: u8) -> Strength {
    let shift = if sharpness > 4 {
        2
    } else {
        u8::from(sharpness > 0)
    };
    let limit = if sharpness > 0 {
        (lvl >> shift).clamp(1, 9u8.saturating_sub(sharpness).max(1))
    } else {
        (lvl >> shift).max(1)
    };
    Strength {
        limit: [limit; 8],
        blimit: [2 * (lvl + 2) + limit; 8],
        thresh: [lvl >> 4; 8],
    }
}

/// What the loop filter needs of a block of 8 by 8 samples of a plane to find its edges.
#[derive(Debug, Clone, Copy)]
struct Cell {
    /// The transform size of the plane.
    tx: u8,
    /// Whether its block has a residual: its transforms' edges are filtered then.
    coded: bool,
    /// The low bits of `x` and of `y`, in luma samples, that are 0 at an edge of its block:
    /// the block's sizes are powers of two.
    masks: [usize; 2],
}

/// The edges of a plane of a superblock.
#[derive(Debug, Clone, Copy, Default)]
struct Edges {
    /// The level of each block of 8 by 8 samples, by row; 0 where it isn't filtered.
    level: [[u8; 8]; 8],
    /// How far the filter of each block's edges reaches ([`Side::reach`]): for the vertical
    /// ones and the horizontal ones, that at its start and that within it, by row of blocks.
    reach: [[[[u8; 8]; 8]; 2]; 2],
}

/// Finds the edges of `plane` of the superblock at (`row`, `col`), in 8x8 blocks.
#[inline]
fn edges(
    grid: &Grid,
    cells: &Cells<'_>,
    plane: usize,
    sub: [usize; 2],
    place: [usize; 2],
) -> Edges {
    let [row, col] = place;
    let [sx, sy] = if plane > 0 { sub } else { [0, 0] };
    let (rows, cols) = (grid.rows, grid.cols);
    let mut edges = Edges::default();
    for cy in 0..8 >> sy {
        for cx in 0..8 >> sx {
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
            let coded = !mi.is_inter() || !mi.skip;
            let cell = Cell {
                tx,
                coded,
                masks: [
                    8 * idx(&t::NUM_8X8_BLOCKS_WIDE_LOOKUP, size_in(sx)) - 1,
                    8 * idx(&t::NUM_8X8_BLOCKS_HIGH_LOOKUP, size_in(sy)) - 1,
                ],
            };
            if let Some(levels) = edges.level.get_mut(cy) {
                put(levels, cx, mi.level);
            }
            // No edge lies within its 8 samples without a residual or with transforms of
            // 8 by 8 samples or more.
            let halves = if coded && tx == 0 { 2 } else { 1 };
            for (pass, reaches) in edges.reach.iter_mut().enumerate() {
                for (e, reaches) in reaches.iter_mut().enumerate().take(halves) {
                    let (ex, ey) = if pass == 0 { (e, 0) } else { (0, e) };
                    let x = (col + (cx << sx)) * 8 + ex * (4 << sx);
                    let y = (row + (cy << sy)) * 8 + ey * (4 << sy);
                    if x >= cols * 8 || y >= rows * 8 || pair(&[x, y], pass) == 0 {
                        continue;
                    }
                    if pass == 1 && sx == 1 && cols % 2 == 1 && e == 1 && x + 8 >= cols * 8 {
                        continue;
                    }
                    let edge = Edge {
                        pass,
                        edge: if pass == 0 { 2 * cx + e } else { 2 * cy + e },
                        x,
                        y,
                    };
                    if let Some(size) = filter_size(&cell, edge, [sx, sy], grid)
                        && let Some(reaches) = reaches.get_mut(cy)
                    {
                        put(reaches, cx, size + 1);
                    }
                }
            }
        }
    }
    edges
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

/// Filters eight lines across an edge with a filter of `SIZE` at most: the first line has
/// `q0` at `at`, the samples of a line are `step` apart, and the lines `next` apart (one of
/// the two is 1). Each size is compiled apart, so that the samples of
/// one stay in registers.
#[inline(always)]
fn filter_edge<T: Sample, V: Lanes, const SIZE: u8>(
    has: V::Has,
    plane: &mut Plane<T>,
    at: usize,
    [step, next]: [usize; 2],
    k: lines::Strength,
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
            T::give(*lane, to.unwrap_or_default());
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
        for (line, row) in V::turned(lanes).into_iter().enumerate() {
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

/// How each level's edges are filtered, by level.
type Strengths = [Strength; 64];

/// Two edges in line, each of eight samples or less, to filter at once: those of two blocks
/// side by side.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Pair<'a> {
    /// Where the first `q0` of the first is in its plane's samples.
    pub(crate) place: usize,
    /// Whether they lie along a row.
    pub(crate) along: bool,
    /// How each is filtered; the second's `q0` starts 8 places on.
    pub(crate) sides: [Side<'a>; 2],
}

/// Filters across the edges `e` of samples of 8 bits.
#[inline(always)]
pub(crate) fn filter_bytes<V: Lanes>(has: V::Has, data: &mut [u8], stride: usize, e: Pair<'_>) {
    let reach = e.sides[0].reach.max(e.sides[1].reach);
    let (plane, place, sides) = ((data, stride), e.place, e.sides);
    match (e.along, reach) {
        (true, 1) => bytes::along::<V::Sixteen, 1>(has, plane, place, sides),
        (true, 2) => bytes::along::<V::Sixteen, 2>(has, plane, place, sides),
        (true, _) => bytes::along::<V::Sixteen, 3>(has, plane, place, sides),
        (false, 1) => bytes::beside::<V::Sixteen, 1>(has, plane, place, sides),
        (false, 2) => bytes::beside::<V::Sixteen, 2>(has, plane, place, sides),
        (false, _) => bytes::beside::<V::Sixteen, 3>(has, plane, place, sides),
    }
}

/// Filters across the edges `e` of samples of `bit_depth` bits, one after the other.
#[inline(always)]
pub(crate) fn filter_words<T: Sample, V: Lanes>(
    has: V::Has,
    plane: &mut Plane<T>,
    e: Pair<'_>,
    bit_depth: u32,
) {
    let stride = plane.stride;
    let steps = if e.along { [stride, 1] } else { [1, stride] };
    for (i, side) in e.sides.into_iter().enumerate() {
        let k = lines::Strength {
            limit: i32::from(side.k.limit[0]),
            blimit: i32::from(side.k.blimit[0]),
            thresh: i32::from(side.k.thresh[0]),
            bit_depth,
        };
        let place = e.place + i * 8 * steps[1];
        match side.reach {
            0 => {}
            1 => filter_edge::<T, V, 0>(has, plane, place, steps, k),
            2 => filter_edge::<T, V, 1>(has, plane, place, steps, k),
            _ => filter_edge::<T, V, 2>(has, plane, place, steps, k),
        }
    }
}

/// The superblock loop filter process (8.8.2) for both passes of `plane` of the superblock
/// at (`row`, `col`), in 8x8 blocks. The samples of a block past the frame's last are
/// filtered with the others: nothing reads them.
#[inline(always)]
fn superblock<T: Sample, V: Lanes>(
    (f, has): (&Frame<'_>, V::Has),
    picture: &mut Picture<T>,
    plane: usize,
    [row, col]: [usize; 2],
    cells: &Cells<'_>,
) {
    let sub = picture.sub;
    let bit_depth = picture.bit_depth;
    let [sx, sy] = if plane > 0 { sub } else { [0, 0] };
    let edges = edges(f.grid, cells, plane, sub, [row, col]);
    let Some(samples) = picture.planes.get_mut(plane) else {
        return;
    };
    let stride = samples.stride;
    let Some(start) = samples.place((col * 8) >> sx, (row * 8) >> sy) else {
        return;
    };
    let mut filter = |along: bool, place: usize, reaches: [u8; 2], levels: [u8; 2]| {
        if reaches == [0; 2] {
            return;
        }
        let k = |level: u8| f.strengths.get(usize::from(level) & 63);
        let (Some(first), Some(second)) = (k(levels[0]), k(levels[1])) else {
            return;
        };
        let side = |reach, k| Side { k, reach };
        let sides = [side(reaches[0], first), side(reaches[1], second)];
        let pair = Pair {
            place,
            along,
            sides,
        };
        T::filter::<V>(has, samples, pair, bit_depth);
    };
    let [across, down] = &edges.reach;
    // The vertical edges of two rows of blocks at a time, from left to right.
    let [first, within] = across;
    let rows = first.as_chunks::<2>().0.iter();
    let rows = rows.zip(within.as_chunks::<2>().0);
    let rows = rows.zip(edges.level.as_chunks::<2>().0);
    for (cy, ((first, within), levels)) in rows.enumerate() {
        let [none_first, none_within] = [first, within].map(|r| *r == [[0; 8]; 2]);
        if none_first && none_within {
            continue;
        }
        for cx in 0..8 >> sx {
            let place = start + 16 * cy * stride + 8 * cx;
            let of = |rows: &[[u8; 8]; 2]| rows.each_ref().map(|r| at(r, cx));
            filter(false, place, of(first), of(levels));
            filter(false, place + 4, of(within), of(levels));
        }
    }
    // The horizontal edges of a row of blocks, two blocks at a time: those at its top, then
    // those within it.
    let [first, within] = down;
    let rows = first.iter().zip(within).zip(&edges.level);
    for (cy, ((first, within), levels)) in rows.enumerate() {
        for (half, reaches) in [first, within].into_iter().enumerate() {
            let pairs = reaches.as_chunks::<2>().0.iter();
            for (cx, (reaches, levels)) in pairs.zip(levels.as_chunks::<2>().0).enumerate() {
                let place = start + (8 * cy + 4 * half) * stride + 16 * cx;
                filter(true, place, *reaches, *levels);
            }
        }
    }
}

/// The loop filter process (8.8) over rows of superblocks, as work on lanes.
struct Rows<'a, 'p, T> {
    f: &'a Frame<'a>,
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
                    let held = f.grid.run(row + r, col).iter().map(Some);
                    for (cell, mi) in cells.iter_mut().zip(held) {
                        *cell = mi.filter(|mi| mi.level > 0);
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
pub(crate) fn filter_rows<T: Sample>(
    f: &Frame<'_>,
    picture: &mut Picture<T>,
    rows: (usize, usize),
) {
    simd::run(Rows { f, picture, rows });
}
