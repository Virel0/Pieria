//! The fast search of an inter frame, for presets with no time to try a block several ways.
//! A square is decided top down from what a cheap motion search measures: one vector from the
//! motion vector stack's vectors and the square above's, by sums of absolute differences read
//! straight from the planes. A square that its vector predicts well enough, or evenly over
//! its quarters, is coded whole, once: predicted as the decoder will and its residual
//! transformed with the DCT, or left out where that costs less. Others are split. Only a
//! block predicted badly is also tried as an intra block.

use super::inter::{Candidate, Choice};
use super::{Search, block};
use crate::frame::{ALLOW_HIGH_PRECISION_MV, Inter, Mv, Node, inter_mode};
use crate::inter::Reference;
use crate::motion::{self, Spot};
use crate::mvcode;
use crate::mvstack::{self, Stack};
use crate::tables::tx_type;

impl Search<'_> {
    /// Decides and reconstructs the square at `r`, `c` of an inter frame, `hint` being the
    /// vector found for the square it is a quarter of.
    pub(super) fn fast_node(
        &mut self,
        r: usize,
        c: usize,
        bsl: u32,
        reference: &Reference<'_>,
        hint: Mv,
    ) -> Node {
        if r >= self.frame.mi_rows || c >= self.frame.mi_cols {
            return Node::Outside;
        }
        let half = 1usize << (bsl - 1);
        let whole = r + half < self.frame.mi_rows && c + half < self.frame.mi_cols;
        if bsl > 1 && !whole {
            return self.fast_split(r, c, bsl, reference, hint);
        }
        let grid = &self.frame.grid;
        let written = |r, c| grid.entry(r, c).written;
        let tile = self.frame.tile;
        let stack = mvstack::find_in(grid, written, tile, (r, c, bsl), ALLOW_HIGH_PRECISION_MV);
        let n = 4usize << bsl;
        let (x, y) = (c * 4, r * 4);
        let area = (n * n) as u64;
        // The quantizer's step in samples: differences well under it leave no coefficients.
        let step = (self.quantizer.ac() as u64 / 8).max(1);
        let spot = Spot {
            x,
            y,
            n,
            frame: (self.frame.width, self.frame.height),
        };
        let [source, ..] = self.frame.source;
        let starts = [stack.mv(0), hint, stack.mv(1), [0, 0]];
        let origin = stack.pred(inter_mode::NEWMV, 0);
        let work = (self.lambda.sqrt(), area * step / 16);
        let (mv, sad) = motion::search_fast(reference, source, &spot, (&starts, origin), work);
        if bsl > 1 && self.splits(reference, &spot, mv, sad, step) {
            return self.fast_split(r, c, bsl, reference, mv);
        }
        let sources = [
            block(&self.frame.source[0], x, y, n),
            block(&self.frame.source[1], x / 2, y / 2, n / 2),
            block(&self.frame.source[2], x / 2, y / 2, n / 2),
        ];
        let mv = if sad > work.1 {
            let target = motion::Target {
                source: &sources[0],
                x,
                y,
                n,
                frame: spot.frame,
                bit_depth: self.frame.bit_depth,
            };
            motion::refine(reference, &target, (mv, origin), work.0)
        } else {
            mv
        };
        let candidate = candidate(&stack, mv);
        let kinds = [tx_type::DCT_DCT];
        let choice: Choice = self.evaluate(&candidate, (x, y, bsl), reference, &sources, &kinds);
        let intra = bsl < 4 && !choice.skip && sad > area * step * 2;
        self.settle(r, c, bsl, choice, intra).0
    }

    /// Whether the square `spot`, predicted by `mv` with the sum of absolute differences
    /// `sad`, is split: a 64 × 64 square unless it can go without residual, a smaller one if
    /// it is predicted badly and one quarter much worse than the rest.
    fn splits(&self, reference: &Reference<'_>, spot: &Spot, mv: Mv, sad: u64, step: u64) -> bool {
        let area = (spot.n * spot.n) as u64;
        if spot.n == 64 {
            return sad * 8 > area * step;
        }
        if sad * 8 <= area * step {
            return false;
        }
        let half = spot.n / 2;
        let whole = (i64::from(mv[1] >> 3), i64::from(mv[0] >> 3));
        let part = (mv[1] & 4 != 0, mv[0] & 4 != 0);
        let [source, ..] = self.frame.source;
        let worst = [(0, 0), (half, 0), (0, half), (half, half)]
            .into_iter()
            .map(|(ox, oy)| reference.sad(source, (spot.x + ox, spot.y + oy, half), whole, part))
            .max()
            .unwrap_or(0);
        spot.n == 32 || worst * 8 > sad * 3
    }

    fn fast_split(
        &mut self,
        r: usize,
        c: usize,
        bsl: u32,
        reference: &Reference<'_>,
        hint: Mv,
    ) -> Node {
        let half = 1usize << (bsl - 1);
        let a = self.fast_node(r, c, bsl - 1, reference, hint);
        let b = self.fast_node(r, c + half, bsl - 1, reference, hint);
        let d = self.fast_node(r + half, c, bsl - 1, reference, hint);
        let e = self.fast_node(r + half, c + half, bsl - 1, reference, hint);
        Node::Split(Box::new([a, b, d, e]))
    }
}

/// How the vector `mv` is coded with `stack`: as the mode that predicts it exactly where one
/// does, else as `NEWMV` from the stack's first entry, or as `NEARESTMV`'s own vector where
/// the difference can't be coded.
fn candidate(stack: &Stack, mv: Mv) -> Candidate {
    let of = |mode, ref_mv_idx, mv, bits| Candidate {
        inter: Inter {
            mode,
            ref_mv_idx,
            mv,
        },
        bits,
    };
    let nearest = stack.pred(inter_mode::NEARESTMV, 0);
    if mv == nearest {
        return of(inter_mode::NEARESTMV, 0, mv, 1.0);
    }
    if mv == [0, 0] {
        return of(inter_mode::GLOBALMV, 0, mv, 2.5);
    }
    if mv == stack.pred(inter_mode::NEARMV, 1) {
        return of(inter_mode::NEARMV, 1, mv, 3.0);
    }
    let pred = stack.pred(inter_mode::NEWMV, 0);
    let diff = [mv[0] - pred[0], mv[1] - pred[1]];
    if diff
        .iter()
        .all(|&d| mvcode::codable(d, ALLOW_HIGH_PRECISION_MV))
    {
        of(inter_mode::NEWMV, 0, mv, 1.0 + mvcode::estimate_bits(diff))
    } else {
        of(inter_mode::NEARESTMV, 0, nearest, 1.0)
    }
}
