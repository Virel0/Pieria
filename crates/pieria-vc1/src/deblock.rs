//! The in-loop deblocking filter (clause 8.6): the edges between blocks and subblocks are
//! filtered four samples at a time, horizontal edges first and then vertical ones.

use crate::frame::{Frame, Lines};
use crate::simd;
use crate::state::{Mb, Mv};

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
    /// Whether only luma is filtered.
    pub(crate) luma_only: bool,
}

/// What the edges of a macroblock's blocks follow from, block by block (clause 8.6.2).
#[derive(Debug, Clone, Copy, Default)]
struct Blocks {
    /// The quarters with coefficients, as in [`Mb::coded`]; all of an intra block's.
    solid: [u8; 6],
    /// The vectors: a luma block's own, a colour difference block's the one it was predicted
    /// with, and in a field picture whether it refers to the field of the other parity: vectors
    /// are the same only into the same field (clause 10.10.2).
    mv: [(i16, i16, bool); 6],
}

/// The halves (bit 0 the first, bit 1 the second) of the edge between block `one` of `a` and
/// block `two` of `b` that are filtered: `b`'s
/// lies to the right of `a`'s where the edge is a `left` one, else below it.
#[inline(always)]
fn between(a: &Blocks, one: usize, b: &Blocks, two: usize, left: bool) -> u8 {
    let (Some(&before), Some(&after)) = (a.solid.get(one), b.solid.get(two)) else {
        return 0;
    };
    let coded = if left {
        (before >> 1 | after) & 1 | (before >> 2 | after >> 1) & 2
    } else {
        before >> 2 | after & 3
    };
    if a.mv.get(one) == b.mv.get(two) {
        coded
    } else {
        3
    }
}

/// How many masks a macroblock has in each of a row's four groups: the edges above blocks, those
/// through their middles, and the same of vertical ones.
const GROUP: usize = 6;

/// The masks of the edges through the middles of the blocks of `mb`, level and upright.
#[inline]
fn middles(mb: &Mb) -> [[u8; 6]; 2] {
    let (mut across, mut down) = ([0; 6], [0; 6]);
    let (split_across, split_down) = mb.splits();
    if split_across | split_down != 0 {
        let halves = across.iter_mut().zip(&mut down).zip(mb.coded);
        for (blk, ((across, down), coded)) in halves.enumerate() {
            if split_across >> blk & 1 == 1 {
                *across = (coded | coded >> 2) & 3;
            }
            if split_down >> blk & 1 == 1 {
                let pairs = coded | coded >> 1;
                *down = pairs & 1 | pairs >> 1 & 2;
            }
        }
    }
    [across, down]
}

impl Picture<'_> {
    #[inline]
    fn mb(&self, mbx: usize, mby: usize) -> Option<&Mb> {
        self.mbs.get(mby * self.mb_w + mbx)
    }

    /// The blocks of `mb`, the macroblock at (`mbx`, `mby`).
    #[inline]
    fn blocks(&self, mb: &Mb, mbx: usize, mby: usize) -> Blocks {
        let mut blocks = Blocks {
            solid: mb.coded,
            mv: [(mb.chroma_mv.0, mb.chroma_mv.1, mb.chroma_opposite); 6],
        };
        if mb.intra != 0 {
            for (blk, solid) in blocks.solid.iter_mut().enumerate() {
                *solid |= (mb.intra >> blk & 1) * 15;
            }
        }
        let w = self.mb_w * 2;
        for (row, mvs) in blocks.mv.chunks_mut(2).take(2).enumerate() {
            let at = (mby * 2 + row) * w + mbx * 2;
            for (to, mv) in mvs.iter_mut().zip(self.mv.get(at..).unwrap_or_default()) {
                *to = (mv.x, mv.y, mv.opposite);
            }
        }
        blocks
    }

    /// Filters the edges of macroblock row `mby`, and those between it and the row below, on
    /// which every macroblock has to be decoded; the rows are given in turn. The standard has
    /// the whole picture's horizontal edges filtered between blocks, then inside them, then the
    /// vertical ones likewise: that is what comes out, as an edge is done before the later ones
    /// whose samples it shares and after the earlier ones. `masks` is room to work in.
    pub(crate) fn filter_row(&self, frame: &mut Frame, mby: usize, masks: &mut Vec<u8>) {
        let w = self.mb_w;
        masks.clear();
        masks.resize(w * GROUP * 4, 0);
        let mut before = Blocks::default();
        for mbx in 0..w {
            let edges = if self.by_block && !self.between_all {
                self.some_edges(mbx, mby, &mut before)
            } else {
                self.all_edges(mbx, mby)
            };
            for (group, edges) in masks.chunks_mut(w * GROUP).zip(edges) {
                let places = [0, 1, 2 * w, 2 * w + 1].map(|at| at + mbx * 2);
                let chroma = [4 * w, 5 * w].map(|at| at + mbx);
                for (at, edge) in places.into_iter().chain(chroma).zip(edges) {
                    if let Some(to) = group.get_mut(at) {
                        *to = edge;
                    }
                }
            }
        }
        // The two rows of luma blocks, and the colour difference blocks: their planes, their
        // first lines, and their masks' places in a group.
        let (y, c) = (mby * 16, mby * 8);
        let runs = [
            (0, y, 0..2 * w),
            (0, y + 8, 2 * w..4 * w),
            (1, c, 4 * w..5 * w),
            (2, c, 5 * w..6 * w),
        ];
        let planes = if self.luma_only { 2 } else { 4 };
        let groups = if self.by_block { 4 } else { 3 };
        for (kind, group) in masks.chunks(w * GROUP).take(groups).enumerate() {
            for (plane, y, places) in runs.clone().into_iter().take(planes) {
                let masks = group.get(places).unwrap_or_default();
                let (data, stride) = frame.plane_mut(plane);
                let pitch = stride * self.lines.step;
                let at = self.lines.at(y, stride);
                let upright = |data: &mut [u8], at: usize| {
                    simd::uprights(data, at, (8, pitch), false, self.pq(), masks);
                };
                match kind {
                    // The edges below these blocks.
                    0 => simd::level(data, at + 8 * pitch, pitch, self.pq(), masks),
                    1 => simd::level(data, at + 4 * pitch, pitch, self.pq(), masks),
                    2 => upright(data, at),
                    _ => upright(data, at + 4),
                }
            }
        }
    }

    /// Whether the macroblock below (`mbx`, `mby`) is in the picture and in the same slice:
    /// slices are filtered apart (clause 8.6).
    pub(crate) fn joins_below(&self, mbx: usize, mby: usize) -> bool {
        let below = self.mb(mbx, mby + 1);
        mby + 1 < self.mb_h && below.map(|m| m.slice) == self.mb(mbx, mby).map(|m| m.slice)
    }

    /// The masks of the macroblock at (`mbx`, `mby`), block by block, where every edge between
    /// blocks is filtered: of the edges below them, through their middles (in a picture whose
    /// edges are chosen by the blocks' coding), to their left and, upright, through their middles.
    fn all_edges(&self, mbx: usize, mby: usize) -> [[u8; 6]; 4] {
        let below = if self.joins_below(mbx, mby) { 3 } else { 0 };
        let left = if mbx > 0 { 3 } else { 0 };
        let [across, down] = match self.mb(mbx, mby) {
            Some(mb) if self.by_block => middles(mb),
            _ => [[0; 6]; 2],
        };
        [
            [3, 3, below, below, below, below],
            across,
            [left, 3, left, 3, left, left],
            down,
        ]
    }

    /// The same where the edges between blocks are chosen by their coding too. `before` are the
    /// blocks of the macroblock to the left, which this one's take the place of.
    fn some_edges(&self, mbx: usize, mby: usize, before: &mut Blocks) -> [[u8; 6]; 4] {
        let Some(mb) = self.mb(mbx, mby) else {
            return [[0; 6]; 4];
        };
        if mb.intra == 0x3F {
            // Every edge of an intra block is filtered.
            before.solid = [15; 6];
            return self.all_edges(mbx, mby);
        }
        let here = self.blocks(mb, mbx, mby);
        let other = std::mem::replace(before, here);
        let (mut below, mut left) = ([0; 6], [0; 6]);
        if !mb.is_plain() || mb.four_mv {
            [below[0], below[1]] = [0, 1].map(|i| between(&here, i, &here, i + 2, false));
            [left[1], left[3]] = [0, 2].map(|i| between(&here, i, &here, i + 1, true));
        }
        if self.joins_below(mbx, mby)
            && let Some(other) = self.mb(mbx, mby + 1)
        {
            let under = self.blocks(other, mbx, mby + 1);
            [below[2], below[3], below[4], below[5]] =
                [(2, 0), (3, 1), (4, 4), (5, 5)].map(|(i, j)| between(&here, i, &under, j, false));
        }
        if mbx > 0 {
            [left[0], left[2], left[4], left[5]] =
                [(1, 0), (3, 2), (4, 4), (5, 5)].map(|(i, j)| between(&other, i, &here, j, true));
        }
        let [across, down] = middles(mb);
        [below, across, left, down]
    }

    /// `PQUANT` as the kernels take it.
    pub(crate) fn pq(&self) -> i16 {
        self.pquant as i16
    }
}

#[cfg(test)]
mod tests;
