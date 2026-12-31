//! The in-loop deblocking filter (clause 8.6): the edges between blocks and subblocks are
//! filtered four samples at a time, horizontal edges first and then vertical ones.

use crate::frame::{Frame, Lines};
use crate::state::{Mb, Mv};
use crate::tables::small::Transform;

/// Filters one pair of samples across an edge (figures 82 and 83): `p` are the eight samples
/// P1 to P8 across it. Gives the new P4 and P5, or None where they stay; `lead` is whether
/// this is a segment's third pair, which a zero `clip` stops as well.
#[inline(always)]
fn pair(p: [i32; 8], pq: i32) -> Option<(i32, i32)> {
    let a0 = (2 * (p[2] - p[5]) - 5 * (p[3] - p[4]) + 4) >> 3;
    if a0.abs() >= pq {
        return None;
    }
    let a1 = (2 * (p[0] - p[3]) - 5 * (p[1] - p[2]) + 4) >> 3;
    let a2 = (2 * (p[4] - p[7]) - 5 * (p[5] - p[6]) + 4) >> 3;
    let a3 = a1.abs().min(a2.abs());
    if a3 >= a0.abs() {
        return None;
    }
    let sign = if a0 >= 0 { 1 } else { -1 };
    let d = 5 * (sign * a3 - a0) / 8;
    let clip = (p[3] - p[4]) / 2;
    if clip == 0 {
        return None;
    }
    let d = if clip > 0 {
        d.clamp(0, clip)
    } else {
        d.clamp(clip, 0)
    };
    Some((p[3] - d, p[4] + d))
}

/// How many columns of an edge are worked out at once.
const RUN: usize = 64;

/// Filters the segments `wanted` of a horizontal edge: `at` is the first sample below it,
/// `n` its length (a multiple of four), `pitch` the distance between the lines across it.
/// Every column's change is worked out first, then applied a segment at a time: a segment's
/// third pair decides for the others (clause 8.6.4).
pub(crate) fn edge_row(
    data: &mut [u8],
    at: usize,
    pitch: usize,
    n: usize,
    pq: i32,
    mut wanted: impl FnMut(usize) -> bool,
) {
    let Some(first) = at.checked_sub(4 * pitch) else {
        return;
    };
    for start in (0..n).step_by(RUN) {
        let len = RUN.min(n - start);
        let mut p = [[0i16; RUN]; 8];
        for (k, row) in p.iter_mut().enumerate() {
            let from = first + k * pitch + start;
            let Some(src) = data.get(from..from + len) else {
                return;
            };
            for (v, &s) in row.iter_mut().zip(src) {
                *v = i16::from(s);
            }
        }
        // Each column's step, and whether it is taken (figures 82 and 83).
        let [p1, p2, p3, p4, p5, p6, p7, p8] = &p;
        let pq = pq as i16;
        let mut d = [0i16; RUN];
        let mut ok = [0u8; RUN];
        let upper = p1.iter().zip(p2).zip(p3.iter().zip(p4));
        let lower = p5.iter().zip(p6).zip(p7.iter().zip(p8));
        let columns = d.iter_mut().zip(&mut ok).zip(upper.zip(lower));
        for ((d, ok), (((&p1, &p2), (&p3, &p4)), ((&p5, &p6), (&p7, &p8)))) in columns {
            let a0 = (2 * (p3 - p6) - 5 * (p4 - p5) + 4) >> 3;
            let a1 = (2 * (p1 - p4) - 5 * (p2 - p3) + 4) >> 3;
            let a2 = (2 * (p5 - p8) - 5 * (p6 - p7) + 4) >> 3;
            let a3 = a1.abs().min(a2.abs());
            let clip = (p4 - p5) / 2;
            let signed = if a0 >= 0 { a3 } else { -a3 };
            let step = 5 * (signed - a0) / 8;
            *d = step.max(clip.min(0)).min(clip.max(0));
            *ok = u8::from(a0.abs() < pq) & u8::from(a3 < a0.abs()) & u8::from(clip != 0);
        }
        let (above, below) = (first + 3 * pitch + start, first + 4 * pitch + start);
        let steps = d.as_chunks::<4>().0.iter().zip(ok.as_chunks::<4>().0);
        for (s, (d, ok)) in steps.take(len / 4).enumerate() {
            if ok[2] == 0 || !wanted((start / 4) + s) {
                continue;
            }
            for (row, sign) in [(above, -1), (below, 1)] {
                let Some(four) = data.get_mut(row + s * 4..row + s * 4 + 4) else {
                    continue;
                };
                for ((v, &d), &ok) in four.iter_mut().zip(d).zip(ok) {
                    if ok != 0 {
                        *v = (i16::from(*v) + sign * d) as u8;
                    }
                }
            }
        }
    }
}

/// Filters a segment of a vertical edge: four lines `pitch` apart, `at` the first sample
/// after the edge on the first of them.
#[inline]
pub(crate) fn edge_column(data: &mut [u8], at: usize, pitch: usize, pq: i32) {
    let Some(first) = at.checked_sub(4) else {
        return;
    };
    let load = |data: &[u8], k: usize| -> Option<[i32; 8]> {
        let row = data.get(first + k * pitch..)?.first_chunk::<8>()?;
        Some(row.map(i32::from))
    };
    let store = |data: &mut [u8], k: usize, (p4, p5): (i32, i32)| {
        if let Some(two) = data.get_mut(first + k * pitch + 3..first + k * pitch + 5) {
            two.copy_from_slice(&[p4 as u8, p5 as u8]);
        }
    };
    let Some(third) = load(data, 2).and_then(|p| pair(p, pq)) else {
        return;
    };
    store(data, 2, third);
    for k in [0, 1, 3] {
        if let Some(new) = load(data, k).and_then(|p| pair(p, pq)) {
            store(data, k, new);
        }
    }
}

/// What the filter needs of a picture.
pub(crate) struct Picture<'a> {
    pub(crate) mbs: &'a [Mb],
    /// Each luma block's vector, and for a B picture nothing: its edges are all filtered.
    pub(crate) mv: &'a [Mv],
    pub(crate) mb_w: usize,
    pub(crate) mb_h: usize,
    pub(crate) lines: Lines,
    pub(crate) pquant: i32,
    /// Whether edges are chosen by the blocks' coding (P pictures), not all filtered.
    pub(crate) by_block: bool,
    /// Whether every edge between blocks is filtered though those inside them are chosen by
    /// the blocks' coding (B field pictures, clause 10.10.3).
    pub(crate) between_all: bool,
}

/// The plane and size in samples of block `blk`'s plane's macroblock part.
#[inline]
fn plane_of(blk: usize) -> (usize, usize) {
    if blk < 4 { (0, 16) } else { (blk - 3, 8) }
}

impl Picture<'_> {
    #[inline]
    fn mb(&self, mbx: usize, mby: usize) -> Option<&Mb> {
        self.mbs.get(mby * self.mb_w + mbx)
    }

    /// The block above (`vertical` false) or to the left of block `blk` of the macroblock at
    /// (`mbx`, `mby`): its macroblock's place and its number; None at the picture's or the
    /// slice's edge.
    fn neighbour(
        &self,
        mbx: usize,
        mby: usize,
        blk: usize,
        left: bool,
    ) -> Option<(usize, usize, usize)> {
        if left {
            match blk {
                1 | 3 => Some((mbx, mby, blk - 1)),
                0 | 2 => mbx.checked_sub(1).map(|x| (x, mby, blk + 1)),
                _ => mbx.checked_sub(1).map(|x| (x, mby, blk)),
            }
        } else {
            let above = mby.checked_sub(1).filter(|&y| {
                // Slices are filtered apart (clause 8.6).
                self.mb(mbx, y).map(|m| m.slice) == self.mb(mbx, mby).map(|m| m.slice)
            });
            match blk {
                2 | 3 => Some((mbx, mby, blk - 2)),
                0 | 1 => above.map(|y| (mbx, y, blk + 2)),
                _ => above.map(|y| (mbx, y, blk)),
            }
        }
    }

    /// The vector of block `blk` of the macroblock at (`mbx`, `mby`): a luma block's own, a
    /// colour difference block's the one it was predicted with.
    fn vector(&self, mbx: usize, mby: usize, blk: usize) -> (i16, i16, bool) {
        if blk >= 4 {
            return self.mb(mbx, mby).map_or((0, 0, false), |m| {
                (m.chroma_mv.0, m.chroma_mv.1, m.chroma_opposite)
            });
        }
        let (bx, by) = (mbx * 2 + (blk & 1), mby * 2 + (blk >> 1));
        let mv = self
            .mv
            .get(by * self.mb_w * 2 + bx)
            .copied()
            .unwrap_or_default();
        // A field picture's vectors are the same only into the same field (clause 10.10.2).
        (mv.x, mv.y, mv.opposite)
    }

    /// Whether the two halves (bit 0 the first, bit 1 the second) of the edge between block
    /// `blk` and its neighbour above or to the left are filtered (clause 8.6.2).
    fn outer(&self, mbx: usize, mby: usize, blk: usize, left: bool) -> u8 {
        let Some((nx, ny, nblk)) = self.neighbour(mbx, mby, blk, left) else {
            return 0;
        };
        if !self.by_block || self.between_all {
            return 3;
        }
        let (Some(a), Some(b)) = (self.mb(nx, ny), self.mb(mbx, mby)) else {
            return 0;
        };
        if (a.intra >> nblk | b.intra >> blk) & 1 == 1 {
            return 3;
        }
        if self.vector(nx, ny, nblk) != self.vector(mbx, mby, blk) {
            return 3;
        }
        // The neighbour's quarters along the edge, and this block's.
        let (theirs, ours) = (
            a.coded.get(nblk).copied().unwrap_or(0),
            b.coded.get(blk).copied().unwrap_or(0),
        );
        let (near, far): ([u8; 2], [u8; 2]) = if left {
            ([1, 4], [2, 8])
        } else {
            ([1, 2], [4, 8])
        };
        let [first, second] = [0, 1].map(|i: usize| {
            let near = near.get(i).copied().unwrap_or(0);
            let far = far.get(i).copied().unwrap_or(0);
            u8::from(ours & near != 0 || theirs & far != 0)
        });
        first | second << 1
    }

    /// Whether the halves of block `blk`'s inner edge are filtered: the one between an 8 × 4
    /// transform's halves (`left` false) or a 4 × 8 transform's, or a 4 × 4 transform's.
    fn inner(&self, mbx: usize, mby: usize, blk: usize, left: bool) -> u8 {
        if !self.by_block {
            return 0;
        }
        let Some(mb) = self.mb(mbx, mby) else {
            return 0;
        };
        if mb.intra >> blk & 1 == 1 {
            return 0;
        }
        let coded = mb.coded.get(blk).copied().unwrap_or(0);
        let transform = mb.transform.get(blk).copied().unwrap_or_default();
        let split = match transform {
            Transform::T4x4 => true,
            Transform::T8x4 => !left,
            Transform::T4x8 => left,
            Transform::T8x8 => false,
        };
        if !split || coded == 0 {
            return 0;
        }
        let pairs: [u8; 2] = if left { [3, 12] } else { [5, 10] };
        u8::from(coded & pairs[0] != 0) | u8::from(coded & pairs[1] != 0) << 1
    }

    /// Filters every edge of the picture in `frame`, in the standard's order: horizontal
    /// edges between blocks, then inside them; vertical ones likewise.
    pub(crate) fn filter(&self, frame: &mut Frame) {
        for inner in [false, true] {
            if inner && !self.by_block {
                continue;
            }
            for mby in 0..self.mb_h {
                for blk in [0, 2, 4, 5] {
                    self.horizontal_run(frame, mby, blk, inner);
                }
            }
        }
        for inner in [false, true] {
            if inner && !self.by_block {
                continue;
            }
            for mby in 0..self.mb_h {
                for mbx in 0..self.mb_w {
                    for blk in 0..6 {
                        let halves = if inner {
                            self.inner(mbx, mby, blk, true)
                        } else {
                            self.outer(mbx, mby, blk, true)
                        };
                        if halves != 0 {
                            self.vertical_edge(frame, (mbx, mby), blk, inner, halves);
                        }
                    }
                }
            }
        }
    }

    /// Filters the horizontal edge above (or, `inner`, through the middle of) the blocks of
    /// macroblock row `mby` that lie beside block `blk`: blocks 0 and 1, 2 and 3, or one
    /// colour difference plane's.
    fn horizontal_run(&self, frame: &mut Frame, mby: usize, blk: usize, inner: bool) {
        let (plane, size) = plane_of(blk);
        let (data, stride) = frame.plane_mut(plane);
        let y = mby * size + if blk < 4 { (blk >> 1) * 8 } else { 0 } + if inner { 4 } else { 0 };
        let at = self.lines.at(y, stride);
        let pitch = stride * self.lines.step;
        // Two segments to a block; a luma row has two blocks to a macroblock.
        let per_mb = if blk < 4 { 4 } else { 2 };
        let mut cached = (usize::MAX, 0u8);
        edge_row(data, at, pitch, self.mb_w * size, self.pquant, |seg| {
            let block = seg / 2;
            if cached.0 != block {
                let (mbx, b) = (seg / per_mb, if blk < 4 { blk + (block & 1) } else { blk });
                let halves = if inner {
                    self.inner(mbx, mby, b, false)
                } else {
                    self.outer(mbx, mby, b, false)
                };
                cached = (block, halves);
            }
            cached.1 >> (seg & 1) & 1 == 1
        });
    }

    /// Filters the halves `halves` of a vertical edge of block `blk`: its left edge, or the
    /// one through its middle.
    fn vertical_edge(
        &self,
        frame: &mut Frame,
        (mbx, mby): (usize, usize),
        blk: usize,
        inner: bool,
        halves: u8,
    ) {
        let (plane, size) = plane_of(blk);
        let (data, stride) = frame.plane_mut(plane);
        let (mut x, mut y) = (mbx * size, mby * size);
        if blk < 4 {
            x += (blk & 1) * 8;
            y += (blk >> 1) * 8;
        }
        let offset = if inner { 4 } else { 0 };
        let pitch = stride * self.lines.step;
        for half in (0..2).filter(|h| halves >> h & 1 == 1) {
            let at = self.lines.at(y + half * 4, stride) + x + offset;
            edge_column(data, at, pitch, self.pquant);
        }
    }
}

#[cfg(test)]
mod tests;
