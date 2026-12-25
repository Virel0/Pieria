//! The deblocking filter (ITU-T H.264, 8.7) of a picture that is one slice of frame
//! macroblocks with one reference to a list, a macroblock row at a time: each macroblock's vertical edges
//! left to right, then its horizontal ones top to bottom.

use crate::mb::{Kind, Mb, Vector};
use crate::plane::{LIFT, LIFT_C, PAD, Strip};
use crate::tables::chroma_qp;

mod filter;

use filter::{Thresholds, chroma, luma};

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

/// What the filter uses on an edge of `N` lines, if it changes anything there.
fn thresholds<const N: usize>(bs: Strengths, qp: u8) -> Option<Thresholds<N>> {
    let index = usize::from(qp);
    let of = |t: &[u8; 52]| t.get(index).map_or(0, |&v| i16::from(v));
    let (alpha, beta) = (of(&ALPHA), of(&BETA));
    if bs == [0; 4] || alpha == 0 || beta == 0 {
        return None;
    }
    let row = index.checked_sub(17).and_then(|i| TC0.get(i));
    let tc0 = bs.map(|bs| match usize::from(bs).checked_sub(1) {
        Some(i) => row.and_then(|r| r.get(i)).map_or(0, |&v| i16::from(v)),
        None => 0,
    });
    let spread = |v: [i16; 4]| std::array::from_fn(|i| v.get(4 * i / N).copied().unwrap_or(0));
    Some(Thresholds {
        alpha,
        beta,
        bs: spread(bs.map(i16::from)),
        tc0: spread(tc0),
    })
}

/// The strengths along the edge between the 4x4 blocks numbered `edge` − 1 and `edge` across or
/// down `mb`, `edge` 0 being between it and `beside` (8.7.2.1).
fn strengths(mb: &Mb, beside: Option<&Mb>, edge: usize, way: Way) -> Strengths {
    let other = beside.unwrap_or(mb);
    if mb.kind.intra() || other.kind.intra() {
        return if edge == 0 { [4; 4] } else { [3; 4] };
    }
    let before = (edge + 3) % 4;
    std::array::from_fn(|i| {
        let place = |edge: usize| match way {
            Way::Across => (edge, i),
            Way::Down => (i, edge),
        };
        let (p, q) = (place(before), place(edge));
        let coded = |mb: &Mb, (x, y): (usize, usize)| mb.nonzero >> (4 * y + x) & 1 == 1;
        if coded(mb, q) || coded(other, p) {
            return 2;
        }
        // The lists' pictures differ, so blocks that use the same pictures use the same lists;
        // a list neither uses has vectors of zero.
        let at = |(x, y): (usize, usize)| y / 2 * 2 + x / 2;
        let mut apart = mb.lists.get(at(q)) != other.lists.get(at(p));
        for (own, theirs) in mb.mv.iter().zip(&other.mv) {
            let of = |mv: &[Vector; 4], b| mv.get(b).copied().unwrap_or_default();
            let ([ax, ay], [bx, by]) = (of(own, at(q)), of(theirs, at(p)));
            apart |= ax.abs_diff(bx) >= 4 || ay.abs_diff(by) >= 4;
        }
        u8::from(apart)
    })
}

/// Filters row `row`, whose macroblocks are `mbs`, in its strip, which holds the lines above it
/// too, `above` being the macroblocks there.
pub(crate) fn row(strip: &mut Strip, mbs: &[Mb], above: Option<&[Mb]>) {
    let stride = strip.stride;
    let mut left: Option<&Mb> = None;
    for (column, mb) in mbs.iter().enumerate() {
        let up = above.and_then(|a| a.get(column));
        for (way, beside) in [(Way::Across, left), (Way::Down, up)] {
            for edge in 0..4 {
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
                if let Some(t) = thresholds::<16>(bs, mean(qp(mb), other)) {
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
                if let Some(t) = thresholds::<8>(bs, qp) {
                    let (stride, pad) = (stride / 2, PAD / 2);
                    for plane in &mut strip.c {
                        match way {
                            Way::Across => {
                                let at = LIFT_C * stride + pad + 8 * column + 2 * edge;
                                chroma_across(plane, stride, at, &t);
                            }
                            Way::Down => {
                                let at = (LIFT_C + 2 * edge) * stride + pad + 8 * column;
                                chroma_down(plane, stride, at, &t);
                            }
                        }
                    }
                }
            }
        }
        left = Some(mb);
    }
}

/// Filters the vertical luma edge left of sample `at`, over sixteen lines.
fn luma_across(plane: &mut [u8], stride: usize, at: usize, t: &Thresholds<16>) {
    let mut v = [[0i16; 16]; 8];
    let Some(from) = plane.get_mut(at - 4..) else {
        return;
    };
    for (i, line) in from.chunks_mut(stride).take(16).enumerate() {
        for (v, &s) in v.iter_mut().zip(line.iter()) {
            if let Some(v) = v.get_mut(i) {
                *v = i16::from(s);
            }
        }
    }
    if !luma(&mut v, t) {
        return;
    }
    for (i, line) in from.chunks_mut(stride).take(16).enumerate() {
        for (s, v) in line.iter_mut().zip(&v) {
            *s = v.get(i).map_or(0, |&v| v as u8);
        }
    }
}

/// Filters the horizontal luma edge above sample `at`, over sixteen samples.
fn luma_down(plane: &mut [u8], stride: usize, at: usize, t: &Thresholds<16>) {
    let mut v = [[0i16; 16]; 8];
    let Some(from) = plane.get_mut(at - 4 * stride..) else {
        return;
    };
    for (v, line) in v.iter_mut().zip(from.chunks_mut(stride)) {
        if let Some(line) = line.first_chunk::<16>() {
            *v = line.map(i16::from);
        }
    }
    if !luma(&mut v, t) {
        return;
    }
    for (v, line) in v.iter().zip(from.chunks_mut(stride)) {
        if let Some(line) = line.first_chunk_mut::<16>() {
            *line = v.map(|v| v as u8);
        }
    }
}

/// Filters the vertical chroma edge left of sample `at`, over eight lines.
fn chroma_across(plane: &mut [u8], stride: usize, at: usize, t: &Thresholds<8>) {
    let mut v = [[0i16; 8]; 4];
    let Some(from) = plane.get_mut(at - 2..) else {
        return;
    };
    for (i, line) in from.chunks_mut(stride).take(8).enumerate() {
        for (v, &s) in v.iter_mut().zip(line.iter()) {
            if let Some(v) = v.get_mut(i) {
                *v = i16::from(s);
            }
        }
    }
    chroma(&mut v, t);
    for (i, line) in from.chunks_mut(stride).take(8).enumerate() {
        for (s, v) in line.iter_mut().zip(&v) {
            *s = v.get(i).map_or(0, |&v| v as u8);
        }
    }
}

/// Filters the horizontal chroma edge above sample `at`, over eight samples.
fn chroma_down(plane: &mut [u8], stride: usize, at: usize, t: &Thresholds<8>) {
    let mut v = [[0i16; 8]; 4];
    let Some(from) = plane.get_mut(at - 2 * stride..) else {
        return;
    };
    for (v, line) in v.iter_mut().zip(from.chunks_mut(stride)) {
        if let Some(line) = line.first_chunk::<8>() {
            *v = line.map(i16::from);
        }
    }
    chroma(&mut v, t);
    for (v, line) in v.iter().zip(from.chunks_mut(stride)) {
        if let Some(line) = line.first_chunk_mut::<8>() {
            *line = v.map(|v| v as u8);
        }
    }
}
