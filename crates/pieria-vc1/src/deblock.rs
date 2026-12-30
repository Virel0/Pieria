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

/// Filters a segment of four sample pairs across an edge of `data`: `at` is the first
/// sample after the edge of the segment's first pair, `across` the distance between samples
/// across the edge and `along` between pairs.
#[inline]
pub(crate) fn segment(data: &mut [u8], at: usize, across: usize, along: usize, pq: i32) {
    let Some(first) = at.checked_sub(4 * across) else {
        return;
    };
    // Every sample of the segment lies in this window.
    let Some(window) = data.get_mut(first..first + 7 * across + 3 * along + 1) else {
        return;
    };
    let load = |window: &[u8], k: usize| -> [i32; 8] {
        let base = k * along;
        let mut p = [0i32; 8];
        for (i, v) in p.iter_mut().enumerate() {
            *v = window.get(base + i * across).copied().map_or(0, i32::from);
        }
        p
    };
    let store = |window: &mut [u8], k: usize, (p4, p5): (i32, i32)| {
        let base = k * along;
        if let Some(v) = window.get_mut(base + 3 * across) {
            *v = p4 as u8;
        }
        if let Some(v) = window.get_mut(base + 4 * across) {
            *v = p5 as u8;
        }
    };
    // The third pair decides for the others.
    let Some(third) = pair(load(window, 2), pq) else {
        return;
    };
    store(window, 2, third);
    for k in [0, 1, 3] {
        if let Some(new) = pair(load(window, k), pq) {
            store(window, k, new);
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
    fn vector(&self, mbx: usize, mby: usize, blk: usize) -> (i16, i16) {
        if blk >= 4 {
            return self.mb(mbx, mby).map_or((0, 0), |m| m.chroma_mv);
        }
        let (bx, by) = (mbx * 2 + (blk & 1), mby * 2 + (blk >> 1));
        let mv = self
            .mv
            .get(by * self.mb_w * 2 + bx)
            .copied()
            .unwrap_or_default();
        (mv.x, mv.y)
    }

    /// Whether the two halves (bit 0 the first, bit 1 the second) of the edge between block
    /// `blk` and its neighbour above or to the left are filtered (clause 8.6.2).
    fn outer(&self, mbx: usize, mby: usize, blk: usize, left: bool) -> u8 {
        let Some((nx, ny, nblk)) = self.neighbour(mbx, mby, blk, left) else {
            return 0;
        };
        if !self.by_block {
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
        let half = |i: usize| u8::from(ours & near[i] != 0 || theirs & far[i] != 0);
        half(0) | half(1) << 1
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

    /// Filters every edge of the picture in `frame`, in the standard's order.
    pub(crate) fn filter(&self, frame: &mut Frame) {
        // Horizontal edges between blocks, then inside them; vertical ones likewise.
        for (left, inner) in [(false, false), (false, true), (true, false), (true, true)] {
            if inner && !self.by_block {
                continue;
            }
            for mby in 0..self.mb_h {
                for mbx in 0..self.mb_w {
                    for blk in 0..6 {
                        let halves = if inner {
                            self.inner(mbx, mby, blk, left)
                        } else {
                            self.outer(mbx, mby, blk, left)
                        };
                        if halves != 0 {
                            self.edge(frame, (mbx, mby), blk, left, inner, halves);
                        }
                    }
                }
            }
        }
    }

    /// Filters the halves `halves` of an edge of block `blk`: its top or left edge, or the
    /// one through its middle.
    fn edge(
        &self,
        frame: &mut Frame,
        (mbx, mby): (usize, usize),
        blk: usize,
        left: bool,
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
            if left {
                let at = self.lines.at(y + half * 4, stride) + x + offset;
                segment(data, at, 1, pitch, self.pquant);
            } else {
                let at = self.lines.at(y + offset, stride) + x + half * 4;
                segment(data, at, pitch, 1, self.pquant);
            }
        }
    }
}

#[cfg(test)]
mod tests;
