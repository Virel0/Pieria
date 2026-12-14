//! The deblocking filter (ITU-T H.264, 8.7), run over a whole picture once its slices are
//! decoded: macroblock by macroblock in address order, each one's vertical edges left to right,
//! then its horizontal edges top to bottom, luma and both chroma components.

use crate::picture::{Current, Kind, MbInfo};
use crate::simd;
use crate::tables::chroma_qp;

use filter::{CHROMA_LINES, LUMA_LINES, Thresholds};

mod filter;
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

/// Filters a horizontal edge of a plane whose rows are `width` apart: `q0` is the first sample
/// past the edge on its first line; `K` rows are read across it, half each side, each a run of
/// the `N` lines, and `kernel` filters them as lanes, p first, saying whether it changed any.
#[inline(always)]
fn edge_lines<const N: usize, const K: usize>(
    plane: &mut [u8],
    q0: usize,
    width: usize,
    kernel: impl FnOnce(&mut [[i16; N]; K]) -> bool,
) {
    let Some(first) = q0.checked_sub(K / 2 * width) else {
        return;
    };
    let mut v = [[0i16; N]; K];
    for (k, lane) in v.iter_mut().enumerate() {
        let at = first + k * width;
        let Some(row) = plane.get(at..).and_then(<[u8]>::first_chunk::<N>) else {
            return;
        };
        for (d, &s) in lane.iter_mut().zip(row) {
            *d = i16::from(s);
        }
    }
    if !kernel(&mut v) {
        return;
    }
    for (k, lane) in v.iter().enumerate() {
        let at = first + k * width;
        if let Some(row) = plane.get_mut(at..at + N) {
            for (s, &d) in row.iter_mut().zip(lane) {
                *s = d as u8;
            }
        }
    }
}

/// Filters a vertical edge of a plane `width` wide whose first line's first sample past the
/// edge is at `q0`: each of its `N` lines a row of `K` samples, filtered by `line`.
#[inline(always)]
fn vertical_edge<const N: usize, const K: usize>(
    plane: &mut [u8],
    width: usize,
    q0: usize,
    line: impl Fn(&mut [u8; K], usize),
) {
    let Some(first) = q0.checked_sub(K / 2) else {
        return;
    };
    for i in 0..N {
        let at = first + i * width;
        if let Some(run) = plane.get_mut(at..).and_then(<[u8]>::first_chunk_mut::<K>) {
            line(run, i);
        }
    }
}

/// Filters a vertical luma edge of a plane `width` wide whose first line's first sample past
/// the edge is at `q0`: its 16 rows of 8 samples turned into 8 lanes of 16 lines
/// ([`simd::rows_to_lanes`]), filtered side by side, and turned back.
#[inline(always)]
fn vertical_luma(plane: &mut [u8], width: usize, q0: usize, t: &Thresholds<LUMA_LINES>) {
    let Some(first) = q0.checked_sub(4) else {
        return;
    };
    let mut rows = [[0u8; 8]; LUMA_LINES];
    for (i, row) in rows.iter_mut().enumerate() {
        let at = first + i * width;
        let Some(run) = plane.get(at..).and_then(<[u8]>::first_chunk::<8>) else {
            return;
        };
        *row = *run;
    }
    let lanes = simd::rows_to_lanes(&rows);
    let mut v = lanes.map(|l| l.map(i16::from));
    if !filter::luma(&mut v, t) {
        return;
    }
    let rows = simd::lanes_to_rows(&v.map(|l| l.map(|s| s as u8)));
    for (i, row) in rows.iter().enumerate() {
        let at = first + i * width;
        if let Some(run) = plane.get_mut(at..).and_then(<[u8]>::first_chunk_mut::<8>) {
            *run = *row;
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

/// Filters macroblock `mb`, `q`: its vertical edges then its horizontal ones, each against the
/// macroblock across it (`p` of each edge, `q` itself inside), with strengths `bs` (vertical,
/// horizontal; by edge), luma then each chroma component.
fn macroblock(
    pic: &mut Current,
    (mb, q): (usize, &MbInfo),
    p: [[&MbInfo; 2]; 2],
    bs: [[[u8; 4]; 4]; 2],
) {
    let offsets = (q.filter.1, q.filter.2);
    let width = pic.planes.width;
    let cw = width / 2;
    let (mx, my) = ((mb % pic.mbs_x) * 16, (mb / pic.mbs_x) * 16);
    let across = |vertical: usize, k: usize| {
        p.get(vertical)
            .and_then(|p| p.get(usize::from(k != 0)))
            .copied()
            .unwrap_or(q)
    };
    let [vertical, horizontal] = bs;
    for (k, &b) in vertical.iter().enumerate() {
        if b == [0; 4] {
            continue;
        }
        let p = across(0, k);
        let t = thresholds::<LUMA_LINES>(b, (qp(p) + qp(q) + 1) >> 1, offsets);
        let q0 = my * width + mx + 4 * k;
        vertical_luma(&mut pic.planes.y, width, q0, &t);
        if k % 2 == 1 {
            continue;
        }
        for comp in 0..2 {
            let t = thresholds::<CHROMA_LINES>(b, chroma_qp_av(p, q, comp), offsets);
            let plane = if comp == 0 {
                &mut pic.planes.cb
            } else {
                &mut pic.planes.cr
            };
            let q0 = (my / 2) * cw + mx / 2 + 2 * k;
            vertical_edge::<CHROMA_LINES, 4>(plane, cw, q0, |l, i| {
                filter::chroma_row(l, &t, i);
            });
        }
    }
    for (k, &b) in horizontal.iter().enumerate() {
        if b == [0; 4] {
            continue;
        }
        let p = across(1, k);
        let t = thresholds::<LUMA_LINES>(b, (qp(p) + qp(q) + 1) >> 1, offsets);
        let q0 = (my + 4 * k) * width + mx;
        edge_lines::<LUMA_LINES, 8>(&mut pic.planes.y, q0, width, |v| filter::luma(v, &t));
        if k % 2 == 1 {
            continue;
        }
        for comp in 0..2 {
            let t = thresholds::<CHROMA_LINES>(b, chroma_qp_av(p, q, comp), offsets);
            let plane = if comp == 0 {
                &mut pic.planes.cb
            } else {
                &mut pic.planes.cr
            };
            let q0 = (my / 2 + 2 * k) * cw + mx / 2;
            edge_lines::<CHROMA_LINES, 4>(plane, q0, cw, |v| filter::chroma(v, &t));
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
        let m = pic.mb(mb);
        if m.kind == Kind::None || m.filter.0 == 1 {
            continue;
        }
        let across = |pic: &Current, n: Option<usize>| {
            let n = n?;
            let other = pic.mb(n);
            (other.kind != Kind::None && (m.filter.0 != 2 || other.slice == m.slice))
                .then_some((n, other))
        };
        let left = across(pic, (mb % mbs_x != 0).then(|| mb - 1));
        let top = across(pic, mb.checked_sub(mbs_x));
        let inner: &[usize] = if m.transform_8x8 { &[2] } else { &[1, 2, 3] };
        let uniform = !m.kind.intra() && strength::uniform(pic, mb);
        let mut bs = [[[0u8; 4]; 4]; 2];
        for (dir, (edges, outer)) in bs.iter_mut().zip([left, top]).enumerate() {
            let vertical = dir == 0;
            if let (Some((n, p)), Some(e)) = (outer, edges.get_mut(0)) {
                *e = strength::strengths(pic, (mb, &m), (n, &p), (vertical, 0), uniform);
            }
            for &k in inner {
                if let Some(e) = edges.get_mut(k) {
                    *e = strength::strengths(pic, (mb, &m), (mb, &m), (vertical, k), uniform);
                }
            }
        }
        if bs == [[[0; 4]; 4]; 2] {
            continue;
        }
        let (lp, tp) = (left.map_or(m, |(_, p)| p), top.map_or(m, |(_, p)| p));
        macroblock(pic, (mb, &m), [[&lp, &m], [&tp, &m]], bs);
    }
}
