//! Trying to code a block from other pictures: with a neighbour's motion, with or without
//! levels, and with vectors searched for.

use std::ops::Range;

use super::motion::{apart, vector_bits};
use super::{Block, Coding};
use crate::cu::{Cell, Cu, Motion, Mv, Pred};
use crate::inter::{From, Reach, one, two};
use crate::mvpred::{Past, merge, predictors};
use crate::params::{Kind, PAST_LIST, merge_most};
use crate::pixels::{Lines, left};
use crate::sample::Sample;
use crate::tables::contexts::ctx;
use crate::tone::weighted;
use crate::trial::{Trial, transform_block};

impl<T: Sample> Coding<'_, T> {
    /// Predicts the block of `n` luma samples at `at` with `motion` into `recon`, a line of
    /// each plane the block's size, those of the planes that `planes` names.
    pub(super) fn predict(
        &mut self,
        (at, n): ([usize; 2], usize),
        motion: &Motion,
        recon: &mut [Vec<u16>; 3],
        planes: Range<usize>,
    ) {
        let recon = recon.iter_mut().enumerate();
        for (p, recon) in recon.take(planes.end).skip(planes.start) {
            let shift = usize::from(p > 0);
            let (at, n) = (at.map(|v| v >> shift), n >> shift);
            self.fill(p, (at, n), motion);
            self.mix(p, n, motion, recon);
        }
    }

    /// Fills the scratch of each list `motion` uses with its prediction of the block of `n`
    /// samples at `at` of plane `p`.
    fn fill(&mut self, p: usize, (at, n): ([usize; 2], usize), motion: &Motion) {
        let depth = self.pic.shape.depth;
        let s = &mut self.row.scratch;
        for (list, fine) in s.fine.iter_mut().enumerate() {
            let (Some(reference), true) =
                (self.refs.get(list).copied().flatten(), motion.uses(list))
            else {
                continue;
            };
            let from = From {
                reference,
                plane: p,
                depth,
            };
            let mv = motion.mv.get(list).copied().unwrap_or_default();
            from.predict(at, mv, [n, n], &mut s.lines, fine);
        }
    }

    /// Makes the prediction of plane `p` of a block, `n` samples across there, of what the
    /// scratch holds for the lists that `motion` uses.
    pub(super) fn mix(&self, p: usize, n: usize, motion: &Motion, recon: &mut [u16]) {
        let depth = self.pic.shape.depth;
        let [first, second] = &self.row.scratch.fine;
        let count = n * n;
        let (Some(first), Some(second), Some(recon)) = (
            first.get(..count),
            second.get(..count),
            recon.get_mut(..count),
        ) else {
            return;
        };
        match (motion.uses(0), motion.uses(1)) {
            (true, true) => two(first, second, depth, recon),
            (true, false) => match self.pic.header.fade().and_then(|w| w.get(p).copied()) {
                Some(weight) => weighted(first, weight, depth, recon),
                None => one(first, depth, recon),
            },
            _ => one(second, depth, recon),
        }
    }

    /// The vector into list `list` for the block of `n` luma samples at `at` that another
    /// picture's motion gives.
    pub(super) fn past(&self, list: usize, at: [usize; 2], n: usize) -> Option<Mv> {
        let from = if self.pic.lists.kind == Kind::B {
            PAST_LIST
        } else {
            0
        };
        let reference = self.refs.get(from).copied().flatten()?;
        let past = Past {
            lists: reference.lists,
            motion: &|at| reference.motion(at),
            size: self.pic.shape.coded,
            ctu_log2: self.pic.shape.ctu_log2,
        };
        past.vector(&self.pic.lists, list, at, n)
    }

    /// The vector into list `list` that the look ahead has for the middle of the block of `n` luma
    /// samples at `at`.
    pub(super) fn ahead(&self, at: [usize; 2], n: usize, list: usize) -> Option<Mv> {
        let [x, y] = at.map(|v| (v + n / 2) / 16);
        let columns = self.pic.shape.coded[0] / 16;
        let known = self.pic.starts.get(list).filter(|_| x < columns && n > 8)?;
        known.get(y * columns + x).copied()
    }

    /// Codes what the prediction in the trial second in `pair` leaves of `block`, as transform
    /// units of up to 32 samples, and says which have levels.
    fn levels(&mut self, block: &Block<'_>, pair: &mut [Trial; 2]) -> [u8; 3] {
        let (at, n) = (block.at, block.n());
        let [luma_q, chroma_q] = self.quantisers(false);
        let whole = ctx::CBF_LUMA + usize::from(n < 64);
        let weighs = [(0, whole), (1, ctx::CBF_CHROMA), (2, ctx::CBF_CHROMA)]
            .map(|(p, flag)| self.weigh(block.contexts, p, 0, flag));
        let trial = &mut pair[1];
        let planes = (self.pic.source.planes.first(), trial.recon.first());
        // In a live stream that is what the prediction was chosen by.
        if let (false, (Some(source), Some(pred))) = (self.live_block(), planes) {
            let pred = Lines::from(pred, n, [0; 2]);
            [trial.left, trial.worst] = left(source.block(at), [pred; 2], n);
        }
        let mut cbf = [0u8; 3];
        let units: &[[usize; 2]] = if n == 64 {
            &[[0, 0], [1, 0], [0, 1], [1, 1]]
        } else {
            &[[0, 0]]
        };
        for p in 0..3 {
            let shift = usize::from(p > 0);
            let (at, n) = (at.map(|v| v >> shift), n >> shift);
            let size = n.min(32 >> shift);
            let (Some(source), Some(recon), Some(levels)) = (
                self.pic.source.planes.get(p),
                trial.recon.get_mut(p),
                trial.levels.get_mut(p),
            ) else {
                continue;
            };
            let quantiser = if p == 0 { &luma_q } else { &chroma_q };
            let weigh = weighs.get(p).copied().flatten();
            let s = &mut self.row.scratch;
            for (unit, [dx, dy]) in units.iter().enumerate() {
                let (x, y) = (dx * size, dy * size);
                let lines = source.lines_from(at[0] + x, at[1] + y);
                let levels = levels
                    .get_mut(unit * (1024 >> (2 * shift))..)
                    .unwrap_or_default();
                let coded = if size == n {
                    transform_block(lines, size, quantiser, recon, levels, &mut s.work, weigh)
                } else {
                    // A quarter of the block, taken out and put back.
                    let part = recon.chunks_exact_mut(n).skip(y).take(size);
                    for (to, from) in s.block.chunks_exact_mut(size).zip(part) {
                        to.copy_from_slice(from.get(x..x + size).unwrap_or_default());
                    }
                    let coded = transform_block(
                        lines,
                        size,
                        quantiser,
                        &mut s.block,
                        levels,
                        &mut s.work,
                        weigh,
                    );
                    let part = recon.chunks_exact_mut(n).skip(y).take(size);
                    for (from, to) in s.block.chunks_exact(size).zip(part) {
                        if let Some(to) = to.get_mut(x..x + size) {
                            to.copy_from_slice(from);
                        }
                    }
                    coded
                };
                if let Some(c) = cbf.get_mut(p) {
                    *c |= u8::from(coded) << unit;
                }
            }
        }
        cbf
    }

    /// Tries `block` predicted from other pictures, and leaves the way that costs the least
    /// first in `pair`.
    pub(super) fn inter(&mut self, block: &Block<'_>, pair: &mut [Trial; 2]) {
        let (at, n) = (block.at, block.n());
        let lists = self.pic.lists;
        let reach = Reach::new(at, n, self.pic.shape.coded[0], self.ready);
        let within = |m: &Motion| {
            let held = |(l, mv): (usize, &Mv)| !m.uses(l) || reach.holds(*mv);
            m.mv.iter().enumerate().all(held)
        };
        let candidates = {
            let row = &*self.row;
            let cell = |x: isize, y: isize| -> Cell { row.cell(x, y) };
            let past = |list: usize| self.past(list, at, n);
            merge(
                &lists,
                &cell,
                &past,
                at,
                n,
                usize::from(merge_most(self.pic.shape.thorough)),
            )
        };
        // Each candidate that differs from those before it, skipped; the best one's index.
        let mut best = None;
        for (index, motion) in candidates.iter().enumerate() {
            if !within(motion) || candidates.iter().take(index).any(|m| m == motion) {
                continue;
            }
            self.predict((at, n), motion, &mut pair[1].recon, 0..1);
            // Luma alone may lose more than the best way costs.
            let luma = self.squares(at, n, &pair[1].recon, 0..1);
            if self.pay().cost(self.scaled(luma), 0) >= pair[0].cost {
                continue;
            }
            self.predict((at, n), motion, &mut pair[1].recon, 1..3);
            pair[1].cu = Cu {
                log2: block.log2 as u8,
                pred: Pred::Skip { index: index as u8 },
                motion: *motion,
                cbf: [0; 3],
                ..Cu::NONE
            };
            let chroma = self.squares(at, n, &pair[1].recon, 1..3);
            self.price(block, self.scaled(luma + chroma), pair);
            if pair[0].cu.pred == (Pred::Skip { index: index as u8 }) {
                best = Some(index);
            }
        }
        if let Some(index) = best {
            // The same prediction with levels.
            let [skipped, trial] = pair;
            for (p, (to, from)) in trial.recon.iter_mut().zip(&skipped.recon).enumerate() {
                let count = if p == 0 { n * n } else { n * n / 4 };
                if let (Some(to), Some(from)) = (to.get_mut(..count), from.get(..count)) {
                    to.copy_from_slice(from);
                }
            }
            let motion = skipped.cu.motion;
            let coded = self.with_levels(block, Pred::Merge { index: index as u8 }, motion, pair);
            if !coded {
                // What it leaves says whether the block's quarters are tried.
                (pair[0].worst, pair[0].left) = (pair[1].worst, pair[1].left);
                // A neighbour's motion leaves nothing to code: no vector is searched for. A bare
                // block has no levels whatever it leaves.
                if !self.hold.bare {
                    return;
                }
            }
            // The skipped unit has the same prediction.
            let [first, second] = pair;
            if first.cu.pred == (Pred::Skip { index: index as u8 }) {
                (first.worst, first.left) = (second.worst, second.left);
            }
        }
        let merged = best.map(|index| self.lambda.search(pair[0].left, index as u32 + 1));
        let Some((pred, motion, cost)) = self.searched(block, &candidates, &reach) else {
            return;
        };
        // In a careful stream it is coded in full only if its prediction is as good as the
        // merged one that was: an eighth of the instructions with the same for intra modes.
        if self.pic.shape.careful && merged.is_some_and(|merged| cost > merged) {
            return;
        }
        // The search leaves its luma predictions where it made them.
        let kept = lists.kind == Kind::B || self.pic.shape.careful;
        if kept {
            let [luma, ..] = &mut pair[1].recon;
            self.mix(0, n, &motion, luma);
        }
        let planes = usize::from(kept)..3;
        self.predict((at, n), &motion, &mut pair[1].recon, planes);
        self.with_levels(block, pred, motion, pair);
    }

    /// Prices the trial second in `pair`, which holds `block`'s prediction by `motion`, coded
    /// as `pred` with what the prediction leaves. Says whether that is anything, if a merged
    /// unit is asked for.
    pub(super) fn with_levels(
        &mut self,
        block: &Block<'_>,
        pred: Pred,
        motion: Motion,
        pair: &mut [Trial; 2],
    ) -> bool {
        let cbf = self.levels(block, pair);
        if cbf == [0; 3] && matches!(pred, Pred::Merge { .. }) {
            // A skipped unit, which was tried.
            return false;
        }
        pair[1].cu = Cu {
            log2: block.log2 as u8,
            pred,
            motion,
            cbf,
            ..Cu::NONE
        };
        let error = self.error(block.at, block.n(), &pair[1].recon);
        self.price(block, error, pair);
        true
    }

    /// The vectors searched for `block`, from one list or both, as the syntax has them and as
    /// motion: `candidates`' vectors are where the search starts. The scratch of each list holds
    /// the luma prediction by its vector afterwards, but for the one list of a P picture whose
    /// stream isn't careful.
    fn searched(
        &mut self,
        block: &Block<'_>,
        candidates: &[Motion],
        reach: &Reach,
    ) -> Option<(Pred, Motion, u64)> {
        let (at, n) = (block.at, block.n());
        let lists = self.pic.lists;
        let lambda = self.lambda;
        let count = if lists.kind == Kind::B { 2 } else { 1 };
        let mut found = [Found::NONE; 2];
        for (list, found) in found.iter_mut().enumerate().take(count) {
            let two = {
                let row = &*self.row;
                let cell = |x: isize, y: isize| -> Cell { row.cell(x, y) };
                let past = |list: usize| self.past(list, at, n);
                predictors(&lists, &cell, &past, at, n, list)
            };
            let [first, second] = two;
            let mut starts: Vec<Mv> = two.to_vec();
            let used = candidates.iter().filter(|m| m.uses(list));
            starts.extend(used.filter_map(|m| m.mv.get(list)));
            starts.extend(self.ahead(at, n, list));
            let mv = self.vector_for((at, n), list, first, &starts, reach);
            // With one list there is nothing to weigh the vector against.
            let left = if count == 1 && !self.pic.shape.careful {
                0
            } else {
                self.left_by(at, n, list, mv)
            };
            if left == u32::MAX || self.refs.get(list).copied().flatten().is_none() {
                continue;
            }
            let bits = two.map(|p| vector_bits(apart(mv, p)));
            let (index, predictor, bits) = if bits[1] < bits[0] {
                (1, second, bits[1])
            } else {
                (0, first, bits[0])
            };
            *found = Found {
                mv,
                index,
                difference: apart(mv, predictor).map(|v| v.clamp(-32768, 32767) as i16),
                bits: bits + 1,
                cost: lambda.search(left, bits + 1),
            };
        }
        let [first, second] = found;
        let mut both = u64::MAX;
        if first.cost != u64::MAX && second.cost != u64::MAX {
            let [left, _] = self.left_by_both(at, n);
            both = lambda.search(left, first.bits + second.bits + 1);
        }
        let least = first.cost.min(second.cost).min(both);
        if least == u64::MAX {
            return None;
        }
        let uses = if both == least {
            [true, true]
        } else {
            [first.cost == least, first.cost != least]
        };
        let pick = |used: bool, v: [i16; 2]| if used { v } else { [0; 2] };
        let motion = Motion {
            mv: [pick(uses[0], first.mv), pick(uses[1], second.mv)],
            refs: uses.map(|u| if u { 0 } else { -1 }),
        };
        let pred = Pred::Inter {
            lists: u8::from(uses[0]) | u8::from(uses[1]) << 1,
            mvd: [
                pick(uses[0], first.difference),
                pick(uses[1], second.difference),
            ],
            mvp: [first.index, second.index],
        };
        Some((pred, motion, least))
    }

    /// What the mean of the luma predictions in the scratch, one from each list, leaves of the
    /// block of `n` samples at `at` after a Hadamard transform, and its worst 8x8.
    pub(super) fn left_by_both(&mut self, at: [usize; 2], n: usize) -> [u32; 2] {
        let depth = self.pic.shape.depth;
        let s = &mut self.row.scratch;
        let [first, second] = &s.fine;
        let block = s.block.get_mut(..n * n).unwrap_or_default();
        two(first, second, depth, block);
        let Some(source) = self.pic.source.planes.first() else {
            return [u32::MAX; 2];
        };
        let block = Lines::from(&s.block, n, [0; 2]);
        left(source.block(at), [block; 2], n)
    }
}

/// A vector found for one list.
#[derive(Debug, Clone, Copy)]
struct Found {
    mv: Mv,
    /// Which predictor it is coded against, and what it differs from it by.
    index: u8,
    difference: Mv,
    /// Roughly the bits of that.
    bits: u32,
    /// What it costs, or the most a cost can be if there is none.
    cost: u64,
}

impl Found {
    const NONE: Self = Self {
        mv: [0; 2],
        index: 0,
        difference: [0; 2],
        bits: 0,
        cost: u64::MAX,
    };
}
