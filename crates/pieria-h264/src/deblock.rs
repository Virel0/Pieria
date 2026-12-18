//! The deblocking filter (ITU-T H.264, 8.7), run over a whole picture once its slices are
//! decoded: macroblock by macroblock in address order, each one's vertical edges left to right,
//! then its horizontal edges top to bottom, luma and both chroma components.

use crate::picture::{Current, Kind, MbInfo, held};
use crate::simd;
use crate::tables::chroma_qp;

use crate::simd::Edge;
use filter::{CHROMA_LINES, LUMA_LINES, Thresholds};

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
/// which has no tC0.
#[derive(Debug, Clone, Copy)]
struct Params {
    alpha: u8,
    beta: u8,
    tc0: [i8; 5],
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
        tc0: [-1, t1, t2, t3, 0],
    }
}

/// What the vector code filters an edge with ([`Edge`]): bS `bs` by quarter, with the
/// thresholds `p` of lanes 0 to 7 and of lanes 8 to 15, a luma edge's 16 lines a quarter to 4
/// lanes, a chroma edge's 8 lines of each component a quarter to 2. An edge's bS is 4 on every
/// quarter or on none (only an intra macroblock gives 4, to the whole edge it is on).
#[inline]
fn lanes(bs: [u8; 4], p: &[Params; 2], chroma: bool) -> Edge {
    // Each quarter's tC0 at each half's thresholds, then spread over the lanes.
    let [[a0, a1, a2, a3], [b0, b1, b2, b3]] =
        [&p[0], &p[1]].map(|p| bs.map(|b| p.tc0.get(usize::from(b)).copied().unwrap_or(0)));
    let tc0 = if chroma {
        [
            a0, a0, a1, a1, a2, a2, a3, a3, b0, b0, b1, b1, b2, b2, b3, b3,
        ]
    } else {
        [
            a0, a0, a0, a0, a1, a1, a1, a1, b2, b2, b2, b2, b3, b3, b3, b3,
        ]
    };
    Edge {
        alpha: [p[0].alpha, p[1].alpha],
        beta: [p[0].beta, p[1].beta],
        tc0,
        strong: bs == [4; 4],
    }
}

/// [`lanes`] at average QP `qp_av` for lanes 0 to 7 and for lanes 8 to 15 and the slice's
/// offsets.
fn edge(bs: [u8; 4], qp_av: [i32; 2], offsets: (i8, i8), chroma: bool) -> Edge {
    lanes(bs, &qp_av.map(|qp| params(qp, offsets)), chroma)
}

/// Filters a luma edge of a plane whose lines are `stride` apart, `q0` being the first sample
/// past the edge on its first line, with `e`: a horizontal edge's lines are columns of the
/// plane, read as its rows p3 to q3, and a vertical edge's 16 lines rows of 8 samples, turned
/// into lanes ([`simd::rows_to_lanes`]) and back.
#[inline(always)]
fn luma(plane: &mut [u8], q0: usize, stride: usize, vertical: bool, e: &Edge) {
    if vertical {
        let Some(first) = q0.checked_sub(4) else {
            return;
        };
        let mut rows = [[0u8; 8]; LUMA_LINES];
        for (i, row) in rows.iter_mut().enumerate() {
            let at = first + i * stride;
            let Some(run) = plane.get(at..).and_then(<[u8]>::first_chunk::<8>) else {
                return;
            };
            *row = *run;
        }
        let mut lanes = simd::rows_to_lanes(&rows);
        if !simd::luma_edge(&mut lanes, e) {
            return;
        }
        for (i, row) in simd::lanes_to_rows(&lanes).iter().enumerate() {
            let at = first + i * stride;
            if let Some(run) = plane.get_mut(at..).and_then(<[u8]>::first_chunk_mut::<8>) {
                *run = *row;
            }
        }
        return;
    }
    let Some(first) = q0.checked_sub(4 * stride) else {
        return;
    };
    let mut rows = [[0u8; 16]; 8];
    for (k, row) in rows.iter_mut().enumerate() {
        let at = first + k * stride;
        let Some(run) = plane.get(at..).and_then(<[u8]>::first_chunk::<16>) else {
            return;
        };
        *row = *run;
    }
    if !simd::luma_edge(&mut rows, e) {
        return;
    }
    for (k, row) in rows.iter().enumerate().take(7).skip(1) {
        let at = first + k * stride;
        if let Some(run) = plane.get_mut(at..).and_then(<[u8]>::first_chunk_mut::<16>) {
            *run = *row;
        }
    }
}

/// Filters a chroma edge of both components, Cb's lines as lanes 0 to 7 and Cr's as 8 to 15,
/// as [`luma`] does: lines `stride` apart, `q0` the first sample past the edge on the first.
#[inline(always)]
fn chroma(cb: &mut [u8], cr: &mut [u8], q0: usize, stride: usize, vertical: bool, e: &Edge) {
    let mut rows = [[0u8; 16]; 4];
    if vertical {
        let Some(first) = q0.checked_sub(2) else {
            return;
        };
        // Each line's p1 to q1 as a row of 8, Cb's 8 lines then Cr's, turned into lanes.
        let mut lines = [[0u8; 8]; 16];
        for (pair, plane) in lines
            .as_chunks_mut::<CHROMA_LINES>()
            .0
            .iter_mut()
            .zip([&*cb, &*cr])
        {
            for (i, line) in pair.iter_mut().enumerate() {
                let at = first + i * stride;
                let (Some(run), Some(d)) = (
                    plane.get(at..).and_then(<[u8]>::first_chunk::<4>),
                    line.first_chunk_mut::<4>(),
                ) else {
                    return;
                };
                *d = *run;
            }
        }
        let [l0, l1, l2, l3, ..] = simd::rows_to_lanes(&lines);
        rows = [l0, l1, l2, l3];
        if !simd::chroma_edge(&mut rows, e) {
            return;
        }
        let [_, p0, q0, _] = &rows;
        for (c, plane) in [cb, cr].into_iter().enumerate() {
            for i in 0..CHROMA_LINES {
                let at = first + 1 + i * stride;
                let (Some(run), Some(&a), Some(&b)) = (
                    plane.get_mut(at..).and_then(<[u8]>::first_chunk_mut::<2>),
                    p0.get(8 * c + i),
                    q0.get(8 * c + i),
                ) else {
                    continue;
                };
                *run = [a, b];
            }
        }
        return;
    }
    let Some(first) = q0.checked_sub(2 * stride) else {
        return;
    };
    for (k, row) in rows.iter_mut().enumerate() {
        let at = first + k * stride;
        let (Some(a), Some(b)) = (
            cb.get(at..).and_then(<[u8]>::first_chunk::<8>),
            cr.get(at..).and_then(<[u8]>::first_chunk::<8>),
        ) else {
            return;
        };
        let (lo, hi) = row.split_at_mut(8);
        lo.copy_from_slice(a);
        hi.copy_from_slice(b);
    }
    if !simd::chroma_edge(&mut rows, e) {
        return;
    }
    for (k, row) in rows.iter().enumerate().take(3).skip(1) {
        let at = first + k * stride;
        let (lo, hi) = row.split_at(8);
        for (plane, half) in [&mut *cb, &mut *cr].into_iter().zip([lo, hi]) {
            if let Some(run) = plane.get_mut(at..at + 8) {
                run.copy_from_slice(half);
            }
        }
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
fn chroma_qp_av(p: &MbInfo, q: &MbInfo, comp: usize) -> i32 {
    let qpc = |m: &MbInfo| {
        let offset = i32::from(m.chroma_offsets.get(comp).copied().unwrap_or(0));
        i32::from(chroma_qp(qp(m), offset))
    };
    (qpc(p) + qpc(q) + 1) >> 1
}

/// Filters macroblock `q`, whose first 4x4 block is at `origin` of the grid: its vertical edges
/// then its horizontal ones, each against the macroblock across it (`outer`'s left and top
/// for the first of each, `q` itself inside), with strengths `bs` (vertical, horizontal; by
/// edge), luma then each chroma component. The thresholds of the inner edges are worked out
/// once, and serve an outer edge too where the macroblock across it has `q`'s QPs.
fn macroblock(
    pic: &mut Current,
    (origin, q): ((usize, usize), &MbInfo),
    outer: [&MbInfo; 2],
    bs: &[[[u8; 4]; 4]; 2],
) {
    let offsets = (q.filter.1, q.filter.2);
    let width = pic.planes.width;
    let cw = width / 2;
    let (mx, my) = (origin.0 * 4, origin.1 * 4);
    // Within the planes as held, which may start below the picture's top.
    let (luma_base, chroma_base) = (pic.planes.base(width, 16), pic.planes.base(cw, 8));
    let inner_luma = [params(qp(q), offsets); 2];
    let inner_chroma = [0, 1].map(|comp| params(chroma_qp_av(q, q, comp), offsets));
    for (dir, (edges, p)) in bs.iter().zip(outer).enumerate() {
        let vertical = dir == 0;
        for (k, &b) in edges.iter().enumerate() {
            if b == [0; 4] {
                continue;
            }
            let alike = k != 0 || (qp(p) == qp(q) && p.chroma_offsets == q.chroma_offsets);
            let e = if alike {
                lanes(b, &inner_luma, false)
            } else {
                edge(b, [(qp(p) + qp(q) + 1) >> 1; 2], offsets, false)
            };
            let (q0, c0) = if vertical {
                (my * width + mx + 4 * k, (my / 2) * cw + mx / 2 + 2 * k)
            } else {
                ((my + 4 * k) * width + mx, (my / 2 + 2 * k) * cw + mx / 2)
            };
            let (q0, c0) = (held(q0, luma_base), held(c0, chroma_base));
            luma(&mut pic.planes.y, q0, width, vertical, &e);
            if k % 2 == 1 {
                continue;
            }
            let e = if alike {
                lanes(b, &inner_chroma, true)
            } else {
                let qp_av = [0, 1].map(|comp| chroma_qp_av(p, q, comp));
                edge(b, qp_av, offsets, true)
            };
            let planes = &mut pic.planes;
            chroma(&mut planes.cb, &mut planes.cr, c0, cw, vertical, &e);
        }
    }
}

/// Runs the deblocking filter over macroblock rows `range` of the picture, in order; the rows
/// above them must have been filtered already.
pub(crate) fn rows(pic: &mut Current, range: std::ops::Range<usize>) {
    if pic.mbaff {
        mbaff::rows(pic, range);
        return;
    }
    let mbs_x = pic.mbs_x;
    for mb in range.start * mbs_x..range.end * mbs_x {
        let (mx, my) = (mb % mbs_x, mb / mbs_x);
        let m = pic.mb(mb);
        if m.kind == Kind::None || m.filter.0 == 1 {
            continue;
        }
        let across = |pic: &Current, n: Option<usize>| {
            let other = pic.mb(n?);
            (other.kind != Kind::None && (m.filter.0 != 2 || other.slice == m.slice))
                .then_some(other)
        };
        let left = across(pic, (mx != 0).then(|| mb - 1));
        let top = across(pic, mb.checked_sub(mbs_x));
        let origin = (mx * 4, my * 4);
        let bs = strength::macroblock(pic, (&m, origin), [left.as_ref(), top.as_ref()]);
        if bs == [[[0; 4]; 4]; 2] {
            continue;
        }
        macroblock(
            pic,
            (origin, &m),
            [&left.unwrap_or(m), &top.unwrap_or(m)],
            &bs,
        );
    }
}
