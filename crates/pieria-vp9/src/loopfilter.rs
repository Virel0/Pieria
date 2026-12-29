//! The loop filter process (8.8): each superblock's edges between prediction blocks and
//! transform blocks smoothed, vertical edges first, then horizontal ones, a plane at a time.

pub(crate) mod bytes;
mod edges;
pub(crate) mod lanes;
pub(crate) mod lines;

use bytes::{Side, Strength};
use edges::Edges;

use crate::grid::Grid;
use crate::picture::{Picture, Plane, Sample};
use crate::simd::{self, Job, Lanes};

/// What the loop filter needs of a frame besides its blocks.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Frame<'a> {
    pub(crate) grid: &'a Grid,
    pub(crate) strengths: &'a Strengths,
}

/// How each level's edges are filtered in a frame of `loop_filter_sharpness` `sharpness`.
pub(crate) fn strengths(sharpness: u8) -> Strengths {
    let mut strengths = [Strength::default(); 64];
    for (level, slot) in (0..).zip(&mut strengths) {
        *slot = strength(level, sharpness);
    }
    strengths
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

/// How each level's edges are filtered, by level.
pub(crate) type Strengths = [Strength; 64];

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
pub(crate) fn filter_words<V: Lanes>(
    has: V::Has,
    data: &mut [u16],
    stride: usize,
    e: Pair<'_>,
    bit_depth: u32,
) {
    let next = if e.along { 8 } else { 8 * stride };
    for (i, side) in e.sides.into_iter().enumerate() {
        let k = lines::Strength {
            limit: i32::from(side.k.limit[0]),
            blimit: i32::from(side.k.blimit[0]),
            thresh: i32::from(side.k.thresh[0]),
            bit_depth,
        };
        let (plane, place) = ((&mut *data, stride), e.place + i * next);
        match (e.along, side.reach) {
            (_, 0) => {}
            (true, 1) => lanes::along::<V, 1>(has, plane, place, k),
            (true, 2) => lanes::along::<V, 2>(has, plane, place, k),
            (true, _) => lanes::along::<V, 3>(has, plane, place, k),
            (false, 1) => lanes::beside::<V, 1>(has, plane, place, k),
            (false, 2) => lanes::beside::<V, 2>(has, plane, place, k),
            (false, _) => lanes::beside::<V, 3>(has, plane, place, k),
        }
    }
}

/// A pair of edges of a plane to filter, as work on lanes.
struct Edge<'a, 'p, T> {
    samples: &'p mut Plane<T>,
    pair: Pair<'a>,
    bit_depth: u32,
}

impl<T: Sample> Job for Edge<'_, '_, T> {
    #[inline(always)]
    fn run<V: Lanes>(self, has: V::Has) {
        T::filter::<V>(has, self.samples, self.pair, self.bit_depth);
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
    edges: &Edges,
) {
    let sub = picture.sub;
    let bit_depth = picture.bit_depth;
    let [sx, sy] = if plane > 0 { sub } else { [0, 0] };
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
        let edge = Edge {
            samples: &mut *samples,
            pair,
            bit_depth,
        };
        V::within(has, edge);
    };
    let [across, down] = &edges.reach;
    // The vertical edges of two rows of blocks at a time, from left to right.
    let [first, within] = across;
    let rows = first.as_chunks::<2>().0.iter();
    let rows = rows.zip(within.as_chunks::<2>().0);
    let rows = rows.zip(edges.level.as_chunks::<2>().0);
    for (cy, ((first, within), levels)) in rows.enumerate() {
        let mut left = first[0] | first[1] | within[0] | within[1];
        let mut cx = 0;
        while left != 0 {
            let place = start + 16 * cy * stride + 8 * cx;
            let of = |rows: &[u64; 2]| rows.map(|r| (r >> (8 * cx)) as u8);
            filter(false, place, of(first), of(levels));
            filter(false, place + 4, of(within), of(levels));
            left &= !(0xFF << (8 * cx));
            cx += 1;
        }
    }
    // The horizontal edges of a row of blocks, two blocks at a time: those at its top, then
    // those within it.
    let [first, within] = down;
    let rows = first.iter().zip(within).zip(&edges.level);
    for (cy, ((first, within), levels)) in rows.enumerate() {
        for (half, reaches) in [first, within].into_iter().enumerate() {
            let (mut reaches, mut levels) = (*reaches, *levels);
            let mut place = start + (8 * cy + 4 * half) * stride;
            while reaches != 0 {
                let two = |of: u64| (of as u16).to_le_bytes();
                filter(true, place, two(reaches), two(levels));
                (reaches, levels) = (reaches >> 16, levels >> 16);
                place += 16;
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
                let cells = std::array::from_fn(|r| f.grid.run(row + r, col));
                let [luma, chroma] = Edges::of(&cells, [row, col], [f.grid.rows, f.grid.cols]);
                if luma.level == [0; 8] {
                    continue;
                }
                for (plane, edges) in [&luma, &chroma, &chroma]
                    .into_iter()
                    .enumerate()
                    .take(picture.decoded)
                {
                    superblock::<T, V>((f, has), picture, plane, [row, col], edges);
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
