//! The deblocking filter (ITU-T H.264, 8.7), run over a whole picture once its slices are
//! decoded: macroblock by macroblock in address order, each one's vertical edges left to right,
//! then its horizontal edges top to bottom, luma and both chroma components.

use crate::picture::{Current, Kind, MbInfo, held};
use crate::sample::{Kept, Sample, at_depth};
use crate::tables::chroma_qpc;

use crate::simd::Edge;
use filter::Thresholds;

pub(crate) mod filter;
mod mbaff;
mod strength;

/// α′ by `indexA` (table 8-16).
const ALPHA: [u8; 52] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 4, 4, 5, 6, 7, 8, 9, 10, 12, 13, 15, 17, 20,
    22, 25, 28, 32, 36, 40, 45, 50, 56, 63, 71, 80, 90, 101, 113, 127, 144, 162, 182, 203, 226,
    255, 255,
];

/// β′ by `indexB` (table 8-16).
const BETA: [u8; 52] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 6, 6, 7, 7, 8, 8,
    9, 9, 10, 10, 11, 11, 12, 12, 13, 13, 14, 14, 15, 15, 16, 16, 17, 17, 18, 18,
];

/// tC0′ by `indexA` from 17 and bS from 1 to 3 (table 8-17); 0 below 17.
const TC0: [[u8; 3]; 35] = [
    [0, 0, 1],
    [0, 0, 1],
    [0, 0, 1],
    [0, 0, 1],
    [0, 1, 1],
    [0, 1, 1],
    [1, 1, 1],
    [1, 1, 1],
    [1, 1, 1],
    [1, 1, 1],
    [1, 1, 2],
    [1, 1, 2],
    [1, 1, 2],
    [1, 1, 2],
    [1, 2, 3],
    [1, 2, 3],
    [2, 2, 3],
    [2, 2, 4],
    [2, 3, 4],
    [2, 3, 4],
    [3, 3, 5],
    [3, 4, 6],
    [3, 4, 6],
    [4, 5, 7],
    [4, 5, 8],
    [4, 6, 9],
    [5, 7, 10],
    [6, 8, 11],
    [6, 8, 13],
    [7, 10, 14],
    [8, 11, 16],
    [9, 12, 18],
    [10, 13, 20],
    [11, 15, 23],
    [13, 17, 25],
];

/// The thresholds of an edge of `N` lines with strengths `bs` by quarter, at average QP `qp_av`
/// and the slice's offsets (8.7.2.2).
fn thresholds<const N: usize>(
    bs: [u8; 4],
    qp_av: i32,
    (offset_a, offset_b): (i8, i8),
) -> Thresholds<N> {
    let index_a = (qp_av + i32::from(offset_a)).clamp(0, 51) as usize;
    let index_b = (qp_av + i32::from(offset_b)).clamp(0, 51) as usize;
    let row = index_a.checked_sub(17).and_then(|i| TC0.get(i));
    let tc0 = bs.map(|b| match (row, b) {
        (Some(row), 1..=3) => i16::from(row.get(usize::from(b) - 1).copied().unwrap_or(0)),
        _ => 0,
    });
    let per = N / 4;
    Thresholds {
        alpha: i16::from(ALPHA.get(index_a).copied().unwrap_or(0)),
        beta: i16::from(BETA.get(index_b).copied().unwrap_or(0)),
        bs: std::array::from_fn(|i| i16::from(bs.get(i / per).copied().unwrap_or(0))),
        tc0: std::array::from_fn(|i| tc0.get(i / per).copied().unwrap_or(0)),
    }
}

/// α and β at one average QP and a slice's offsets (table 8-16), and tC0 by bS (table 8-17):
/// -1 for bS 0, which the vector code takes as a lane that isn't filtered, and 0 for bS 4,
/// which has no tC0. Places 5 to 7 are never asked for: they make any three bits a place.
#[derive(Debug, Clone, Copy, Default)]
struct Params {
    alpha: u8,
    beta: u8,
    tc0: [i8; 8],
}

impl Params {
    /// tC0 at strength `bs`, as a byte.
    #[inline(always)]
    fn tc0(&self, bs: u8) -> u8 {
        self.tc0.get(usize::from(bs & 7)).copied().unwrap_or(0) as u8
    }
}

/// [`Params`] at average QP `qp_av` and the slice's offsets (8.7.2.2).
fn params(qp_av: i32, (offset_a, offset_b): (i8, i8)) -> Params {
    let index_a = (qp_av + i32::from(offset_a)).clamp(0, 51) as usize;
    let index_b = (qp_av + i32::from(offset_b)).clamp(0, 51) as usize;
    let row = index_a.checked_sub(17).and_then(|i| TC0.get(i));
    let [t1, t2, t3] = row.copied().unwrap_or_default().map(|t| t as i8);
    Params {
        alpha: ALPHA.get(index_a).copied().unwrap_or(0),
        beta: BETA.get(index_b).copied().unwrap_or(0),
        tc0: [-1, t1, t2, t3, 0, 0, 0, 0],
    }
}

/// [`Params`] at every average QP for one pair of slice offsets: a picture's macroblocks
/// mostly share them, and each asks for three sets.
struct Table {
    offsets: (i8, i8),
    /// From average QP −[`BELOW`] on: a chroma QP at 9 or 10 bits may be below 0.
    by_qp: [Params; 64],
}

/// How far below 0 a chroma QP goes (`QpBdOffset` at 10 bits, 7.4.2.1.1).
const BELOW: i32 = 12;

impl Table {
    /// The table for `offsets`.
    fn new(offsets: (i8, i8)) -> Self {
        Self {
            offsets,
            by_qp: std::array::from_fn(|qp| params(qp as i32 - BELOW, offsets)),
        }
    }

    /// Whether no edge inside macroblock `m`, at its `QPY` and chroma QP offsets, has a
    /// sample to filter, nor one between two such macroblocks: α or β is 0 up to index 15 (table
    /// 8-16), where no difference is below it. A chroma QP is at most `QPY` and its offset (table
    /// 8-15), and an average of two at most the larger.
    #[inline]
    fn idle(&self, m: &MbInfo) -> bool {
        let [cb, cr] = m.chroma_offsets.map(i32::from);
        let index = qp(m) + cb.max(cr).max(0);
        let (a, b) = self.offsets;
        index + i32::from(a.min(b)) < 16
    }

    /// [`params`] at average QP `qp_av`.
    #[inline(always)]
    fn at(&self, qp_av: i32) -> &Params {
        const NOTHING: &Params = &Params {
            alpha: 0,
            beta: 0,
            tc0: [-1; 8],
        };
        debug_assert!((-BELOW..=51).contains(&qp_av), "average QP {qp_av}");
        let place = (qp_av + BELOW) as usize & 63;
        self.by_qp.get(place).unwrap_or(NOTHING)
    }
}

/// What the vector code filters an edge with ([`Edge`]): bS `bs` by quarter, with the
/// thresholds `p` of lanes 0 to 7 and of lanes 8 to 15, a luma edge's 16 lines a quarter to 4
/// lanes, a chroma edge's 8 lines of each component a quarter to 2. An edge's bS is 4 on every
/// quarter or on none (only an intra macroblock gives 4, to the whole edge it is on). Each
/// quarter's tC0 is spread over its lanes by a multiplication.
#[inline]
fn lanes(bs: [u8; 4], p: [&Params; 2], chroma: bool) -> Edge {
    let [b0, b1, b2, b3] = bs;
    let [lo, hi] = if chroma {
        p.map(|p| {
            let quarters = [p.tc0(b0), 0, p.tc0(b1), 0, p.tc0(b2), 0, p.tc0(b3), 0];
            u64::from_le_bytes(quarters) * 0x0101
        })
    } else {
        let pair = |p: &Params, a: u8, b: u8| {
            (u64::from(p.tc0(a)) | u64::from(p.tc0(b)) << 32) * 0x0101_0101
        };
        [pair(p[0], b0, b1), pair(p[1], b2, b3)]
    };
    let tc0 = (u128::from(lo) | u128::from(hi) << 64).to_le_bytes();
    Edge {
        alpha: [p[0].alpha, p[1].alpha],
        beta: [p[0].beta, p[1].beta],
        tc0: tc0.map(|t| t as i8),
        strong: bs == [4; 4],
    }
}

/// [`lanes`] at average QP `qp_av` for lanes 0 to 7 and for lanes 8 to 15 and the slice's
/// offsets.
fn edge(bs: [u8; 4], qp_av: [i32; 2], offsets: (i8, i8), chroma: bool) -> Edge {
    let [lo, hi] = qp_av.map(|qp| params(qp, offsets));
    lanes(bs, [&lo, &hi], chroma)
}

/// Filters a luma edge of the picture, whose lines are `stride` apart, `q0` being the first sample
/// past the edge on its first line, with `e`, where they lie: a horizontal edge's lines are
/// columns of the plane, taken as its rows p3 to q3 ([`Kernels::luma_along`]), and a vertical
/// edge's 16 lines rows of 8 samples ([`Kernels::luma_across`]).
///
/// [`Kernels::luma_along`]: crate::sample::Kernels::luma_along
/// [`Kernels::luma_across`]: crate::sample::Kernels::luma_across
#[inline(always)]
fn luma<S: Kept>(pic: &mut Current, q0: usize, stride: usize, vertical: bool, e: &Edge) {
    let [plane, ..] = S::planes_mut(&mut pic.planes);
    if vertical {
        if let Some(first) = q0.checked_sub(4) {
            S::luma_across(plane, first, stride, e);
        }
        return;
    }
    if let Some(first) = q0.checked_sub(4 * stride) {
        S::luma_along(plane, first, stride, e);
    }
}

/// Filters a chroma edge of both components, Cb's lines as lanes 0 to 7 and Cr's as 8 to 15,
/// as [`luma`] does: lines `stride` apart, `q0` the first sample past the edge on the first.
#[inline(always)]
fn chroma<S: Kept>(pic: &mut Current, q0: usize, stride: usize, vertical: bool, e: &Edge) {
    let [_, cb, cr] = S::planes_mut(&mut pic.planes);
    if vertical {
        if let Some(first) = q0.checked_sub(2) {
            S::chroma_across([cb, cr], first, stride, e);
        }
        return;
    }
    if let Some(first) = q0.checked_sub(2 * stride) {
        S::chroma_along([cb, cr], first, stride, e);
    }
}

/// A macroblock's `QPY` as the filter takes it: 0 for I_PCM (8.7.2.2).
fn qp(m: &MbInfo) -> i32 {
    if m.kind == Kind::Pcm {
        0
    } else {
        i32::from(m.qp)
    }
}

/// The chroma QP average of two macroblocks for component `comp`, each with its own offset.
fn chroma_qp_av<S: Sample>(p: &MbInfo, q: &MbInfo, comp: usize) -> i32 {
    let qpc = |m: &MbInfo| {
        let offset = i32::from(m.chroma_offsets.get(comp).copied().unwrap_or(0));
        chroma_qpc::<S>(qp(m), offset)
    };
    (qpc(p) + qpc(q) + 1) >> 1
}

/// Filters macroblock `q`, whose first 4x4 block is at `origin` of the grid: its vertical edges
/// then its horizontal ones, each against the macroblock across it (`outer`'s left and top
/// for the first of each, `q` itself inside), with strengths `bs` (vertical, horizontal; by
/// edge), luma then each chroma component, with the thresholds `table` holds for `q`'s slice.
/// Those of the inner edges are looked up once, and serve an outer edge too where the
/// macroblock across it has `q`'s QPs.
fn macroblock<S: Kept>(
    pic: &mut Current,
    (origin, q): ((usize, usize), &MbInfo),
    outer: [&MbInfo; 2],
    bs: &[[[u8; 4]; 4]; 2],
    table: &Table,
) {
    let width = pic.planes.width;
    let cw = width / 2;
    let (mx, my) = (origin.0 * 4, origin.1 * 4);
    // Within the planes as held, which may start below the picture's top.
    let (luma_base, chroma_base) = (pic.planes.base(width, 16), pic.planes.base(cw, 8));
    let inner_luma = [table.at(qp(q)); 2];
    let inner_chroma = q
        .chroma_offsets
        .map(|offset| table.at(chroma_qpc::<S>(qp(q), i32::from(offset))));
    for (dir, (edges, p)) in bs.iter().zip(outer).enumerate() {
        let vertical = dir == 0;
        for (k, &b) in edges.iter().enumerate() {
            if b == [0; 4] {
                continue;
            }
            let alike = k != 0 || (qp(p) == qp(q) && p.chroma_offsets == q.chroma_offsets);
            let e = if alike {
                lanes(b, inner_luma, false)
            } else {
                lanes(b, [table.at((qp(p) + qp(q) + 1) >> 1); 2], false)
            };
            let (q0, c0) = if vertical {
                (my * width + mx + 4 * k, (my / 2) * cw + mx / 2 + 2 * k)
            } else {
                ((my + 4 * k) * width + mx, (my / 2 + 2 * k) * cw + mx / 2)
            };
            let (q0, c0) = (held(q0, luma_base), held(c0, chroma_base));
            luma::<S>(pic, q0, width, vertical, &e);
            if k % 2 == 1 {
                continue;
            }
            let e = if alike {
                lanes(b, inner_chroma, true)
            } else {
                let across = [0, 1].map(|comp| table.at(chroma_qp_av::<S>(p, q, comp)));
                lanes(b, across, true)
            };
            chroma::<S>(pic, c0, cw, vertical, &e);
        }
    }
}

/// Runs the deblocking filter over macroblock rows `range` of the picture, in order; the rows
/// above them must have been filtered already.
pub(crate) fn rows(pic: &mut Current, range: std::ops::Range<usize>) {
    at_depth!(pic.bits, S => rows_of::<S>(pic, range));
}

/// [`rows`] of a picture of samples `S`.
fn rows_of<S: Kept>(pic: &mut Current, range: std::ops::Range<usize>) {
    if pic.mbaff {
        mbaff::rows::<S>(pic, range);
        return;
    }
    let mbs_x = pic.mbs_x;
    let mut table: Option<Table> = None;
    for mb in range.start * mbs_x..range.end * mbs_x {
        let (mx, my) = (mb % mbs_x, mb / mbs_x);
        let m = pic.mb(mb);
        if m.kind == Kind::None || m.filter.0 == 1 {
            continue;
        }
        let offsets = (m.filter.1, m.filter.2);
        let table = match &mut table {
            Some(t) if t.offsets == offsets => t,
            other => other.insert(Table::new(offsets)),
        };
        // Where nothing filters at the macroblock's QPs its inner edges are left out, and so is an
        // outer edge where nothing does at those of the macroblock across either.
        let quiet = table.idle(&m);
        let across = |n: Option<usize>| {
            let other = pic.mbs.get(n?)?;
            let filtered = other.kind != Kind::None
                && (m.filter.0 != 2 || other.slice == m.slice)
                && !(quiet && table.idle(other));
            filtered.then_some(other)
        };
        let outer = [
            across((mx != 0).then(|| mb - 1)),
            across(mb.checked_sub(mbs_x)),
        ];
        if quiet && outer.iter().all(Option::is_none) {
            continue;
        }
        let origin = (mx * 4, my * 4);
        let mut bs = strength::macroblock(pic, (&m, origin), outer);
        if quiet {
            bs = bs.map(|[first, ..]| [first, [0; 4], [0; 4], [0; 4]]);
        }
        if bs == [[[0; 4]; 4]; 2] {
            continue;
        }
        let [left, top] = outer.map(|p| p.copied().unwrap_or(m));
        macroblock::<S>(pic, (origin, &m), [&left, &top], &bs, table);
    }
}

#[cfg(test)]
mod tests;
