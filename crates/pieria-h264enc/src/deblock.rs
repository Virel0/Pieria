//! The deblocking filter (ITU-T H.264, 8.7) of a picture that is one slice of frame
//! macroblocks with one reference to a list, a macroblock row at a time: each macroblock's vertical edges
//! left to right, then its horizontal ones top to bottom.

use crate::mb::{Kind, Mb, Vector};
use crate::plane::{LIFT, LIFT_C, PAD, Strip};
use crate::simd;
use crate::tables::chroma_qp;

mod filter;

pub(crate) use filter::Edge;
pub(crate) use filter::{chroma_across_twin, chroma_down_twin, luma_across_twin, luma_down_twin};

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

/// The strengths `bS` of an edge, by quarter.
type Strengths = [u8; 4];

/// Which side of a macroblock's 4x4 blocks an edge lies along.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    /// A vertical edge, filtered across.
    Across,
    /// A horizontal edge, filtered down.
    Down,
}

/// `QPY` as the filter takes it (8.7.2.2).
fn qp(mb: &Mb) -> u8 {
    if mb.kind == Kind::IPcm { 0 } else { mb.qp }
}

/// What the filter uses on an edge at the mean `qp`, whose lines from `quarter[n]` on have the
/// strength `bs[n]`, if it changes anything there.
fn thresholds(bs: Strengths, qp: u8, quarter: [usize; 16]) -> Option<Edge> {
    let index = usize::from(qp);
    let of = |t: &[u8; 52]| t.get(index).copied().unwrap_or(0);
    let (alpha, beta) = (of(&ALPHA), of(&BETA));
    if alpha == 0 || beta == 0 {
        return None;
    }
    let row = index.checked_sub(17).and_then(|i| TC0.get(i));
    let tc0 = bs.map(|bs| match usize::from(bs).checked_sub(1) {
        Some(i) => row.and_then(|r| r.get(i)).map_or(0, |&v| v as i8),
        None => -1,
    });
    Some(Edge {
        alpha,
        beta,
        tc0: quarter.map(|n| tc0.get(n).copied().unwrap_or(-1)),
        strong: bs == [4; 4],
    })
}

/// The quarter of a luma edge each of its lines is in.
const LUMA: [usize; 16] = [0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3];

/// The same of a chroma edge's lines, Cb's and then Cr's.
const CHROMA: [usize; 16] = [0, 0, 1, 1, 2, 2, 3, 3, 0, 0, 1, 1, 2, 2, 3, 3];

/// Whether nothing within `mb` is filtered: one prediction for all of it and no levels.
fn even(mb: &Mb) -> bool {
    let same = |mv: &[Vector; 4]| mv.iter().all(|v| Some(v) == mv.first());
    !mb.kind.intra()
        && mb.nonzero == 0
        && mb.mv.iter().all(same)
        && mb.lists.iter().all(|l| Some(l) == mb.lists.first())
}

/// The strengths along the edge between the 4x4 blocks numbered `edge` − 1 and `edge` across or
/// down `mb`, `edge` 0 being between it and `beside` (8.7.2.1).
fn strengths(mb: &Mb, beside: Option<&Mb>, edge: usize, way: Way) -> Strengths {
    let other = beside.unwrap_or(mb);
    if mb.kind.intra() || other.kind.intra() {
        return if edge == 0 { [4; 4] } else { [3; 4] };
    }
    let before = (edge + 3) % 4;
    // Which of the four blocks beside the edge have levels, on either side.
    let coded = |mb: &Mb, edge: usize| match way {
        Way::Across => {
            let column = mb.nonzero >> edge & 0x1111;
            (column | column >> 3 | column >> 6 | column >> 9) & 15
        }
        Way::Down => mb.nonzero >> (4 * edge) & 15,
    };
    let coded = coded(mb, edge) | coded(other, before);
    // Only 8x8 blocks move apart.
    let mut apart = 0;
    for i in 0..if edge.is_multiple_of(2) { 2 } else { 0 } {
        let place = |edge: usize| match way {
            Way::Across => 2 * i + edge / 2,
            Way::Down => edge / 2 * 2 + i,
        };
        if moves_apart((other, place(before)), (mb, place(edge))) {
            apart |= 3 << (2 * i);
        }
    }
    [0, 1, 2, 3].map(|i| match (coded >> i & 1, apart >> i & 1) {
        (1, _) => 2,
        (_, apart) => apart as u8,
    })
}

/// Whether two 8x8 blocks, each by its macroblock and number, predict from other pictures or by
/// vectors a sample or more apart. The lists' pictures differ, so blocks that use the same
/// pictures use the same lists; a list neither uses has vectors of zero.
fn moves_apart((p, a): (&Mb, usize), (q, b): (&Mb, usize)) -> bool {
    let of = |mv: &[Vector; 4], b: usize| mv.get(b).copied().unwrap_or_default();
    let far = |(theirs, own)| {
        let ([ax, ay], [bx, by]) = (of(theirs, a), of(own, b));
        ax.abs_diff(bx) >= 4 || ay.abs_diff(by) >= 4
    };
    p.lists.get(a) != q.lists.get(b) || p.mv.iter().zip(&q.mv).any(far)
}

/// Filters row `row`, whose macroblocks are `mbs`, in its strip, which holds the lines above it
/// too, `above` being the macroblocks there.
pub(crate) fn row(strip: &mut Strip, mbs: &[Mb], above: Option<&[Mb]>) {
    let stride = strip.stride;
    let mut left: Option<&Mb> = None;
    for (column, mb) in mbs.iter().enumerate() {
        let up = above.and_then(|a| a.get(column));
        let edges = if even(mb) { 1 } else { 4 };
        for (way, beside) in [(Way::Across, left), (Way::Down, up)] {
            for edge in 0..edges {
                let beside = if edge == 0 { beside } else { None };
                if edge == 0 && beside.is_none() || edge % 2 == 1 && mb.transform_8x8 {
                    // Chroma has no edge at the odd ones, so it misses none.
                    continue;
                }
                let bs = strengths(mb, beside, edge, way);
                if bs == [0; 4] {
                    continue;
                }
                let other = qp(beside.unwrap_or(mb));
                let mean = |a: u8, b: u8| ((u16::from(a) + u16::from(b) + 1) >> 1) as u8;
                if let Some(t) = thresholds(bs, mean(qp(mb), other), LUMA) {
                    let at = match way {
                        Way::Across => LIFT * stride + PAD + 16 * column + 4 * edge,
                        Way::Down => (LIFT + 4 * edge) * stride + PAD + 16 * column,
                    };
                    match way {
                        Way::Across => luma_across(&mut strip.y, stride, at, &t),
                        Way::Down => luma_down(&mut strip.y, stride, at, &t),
                    }
                }
                if edge % 2 == 1 {
                    continue;
                }
                let qp = mean(chroma_qp(qp(mb)), chroma_qp(other));
                if let Some(t) = thresholds(bs, qp, CHROMA) {
                    let (stride, pad) = (stride / 2, PAD / 2);
                    match way {
                        Way::Across => {
                            let at = LIFT_C * stride + pad + 8 * column + 2 * edge;
                            chroma_across(&mut strip.c, stride, at, &t);
                        }
                        Way::Down => {
                            let at = (LIFT_C + 2 * edge) * stride + pad + 8 * column;
                            chroma_down(&mut strip.c, stride, at, &t);
                        }
                    }
                }
            }
        }
        left = Some(mb);
    }
}

/// The `N` samples of line `n` of `plane` from its sample `at` on.
#[inline(always)]
fn line<const N: usize>(plane: &mut [u8], at: usize) -> Option<&mut [u8; N]> {
    plane.get_mut(at..)?.first_chunk_mut()
}

/// Filters the vertical luma edge left of sample `at`, over sixteen lines.
fn luma_across(plane: &mut [u8], stride: usize, at: usize, e: &Edge) {
    let mut lines = [[0; 8]; 16];
    for (i, into) in lines.iter_mut().enumerate() {
        if let Some(line) = line(plane, at - 4 + i * stride) {
            *into = *line;
        }
    }
    if simd::luma_across(simd::level(), &mut lines, e) {
        for (i, from) in lines.iter().enumerate() {
            if let Some(line) = line(plane, at - 4 + i * stride) {
                *line = *from;
            }
        }
    }
}

/// Filters the horizontal luma edge above sample `at`, over sixteen samples.
fn luma_down(plane: &mut [u8], stride: usize, at: usize, e: &Edge) {
    let mut lines = [[0; 16]; 8];
    for (i, into) in lines.iter_mut().enumerate() {
        if let Some(line) = line(plane, at + i * stride - 4 * stride) {
            *into = *line;
        }
    }
    if simd::luma_down(simd::level(), &mut lines, e) {
        // The outermost lines never change.
        for (i, from) in lines.iter().enumerate().skip(1).take(6) {
            if let Some(line) = line(plane, at + i * stride - 4 * stride) {
                *line = *from;
            }
        }
    }
}

/// Filters the vertical chroma edges left of sample `at` of both planes, over eight lines each.
fn chroma_across(planes: &mut [Vec<u8>; 2], stride: usize, at: usize, e: &Edge) {
    let mut lines = [[0; 4]; 16];
    for (plane, lines) in planes.iter_mut().zip(lines.as_chunks_mut::<8>().0) {
        for (i, into) in lines.iter_mut().enumerate() {
            if let Some(line) = line(plane, at - 2 + i * stride) {
                *into = *line;
            }
        }
    }
    if simd::chroma_across(simd::level(), &mut lines, e) {
        for (plane, lines) in planes.iter_mut().zip(lines.as_chunks::<8>().0) {
            for (i, from) in lines.iter().enumerate() {
                if let Some(line) = line(plane, at - 2 + i * stride) {
                    *line = *from;
                }
            }
        }
    }
}

/// Filters the horizontal chroma edges above sample `at` of both planes, over eight samples each.
fn chroma_down(planes: &mut [Vec<u8>; 2], stride: usize, at: usize, e: &Edge) {
    let mut lines = [[0; 16]; 4];
    for (i, into) in lines.iter_mut().enumerate() {
        for (plane, into) in planes.iter_mut().zip(into.as_chunks_mut::<8>().0) {
            if let Some(line) = line(plane, at + i * stride - 2 * stride) {
                *into = *line;
            }
        }
    }
    if simd::chroma_down(simd::level(), &mut lines, e) {
        for (i, from) in lines.iter().enumerate().skip(1).take(2) {
            for (plane, from) in planes.iter_mut().zip(from.as_chunks::<8>().0) {
                if let Some(line) = line(plane, at + i * stride - 2 * stride) {
                    *line = *from;
                }
            }
        }
    }
}
