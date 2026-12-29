//! Trying to code a block from other pictures: with a neighbour's motion, with or without
//! levels, and with vectors searched for.

use super::motion::{apart, vector_bits};
use super::{Block, Coding};
use crate::cu::{Cell, Cu, Motion, Mv, Pred};
use crate::inter::{From, Reach, one, two};
use crate::mvpred::{Past, merge, predictors};
use crate::params::{Kind, MERGE_MOST, PAST_LIST};
use crate::pixels::{residual, satd, worst};
use crate::sample::Sample;
use crate::trial::{Trial, transform_block};

impl<T: Sample> Coding<'_, T> {
    /// Predicts the block of `n` luma samples at `at` with `motion` into `recon`, a line of
    /// each plane the block's size.
    fn predict(&mut self, at: [usize; 2], n: usize, motion: &Motion, recon: &mut [Vec<u16>; 3]) {
        let depth = self.pic.shape.depth;
        for (p, recon) in recon.iter_mut().enumerate() {
            let shift = usize::from(p > 0);
            let (at, n) = (at.map(|v| v >> shift), n >> shift);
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
            let [first, second] = &s.fine;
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
                (true, false) => one(first, depth, recon),
                _ => one(second, depth, recon),
            }
        }
    }

    /// The vector into list `list` for the block of `n` luma samples at `at` that another
    /// picture's motion gives.
    fn past(&self, list: usize, at: [usize; 2], n: usize) -> Option<Mv> {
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

    /// Codes what the prediction in the trial second in `pair` leaves of `block`, as transform
    /// units of up to 32 samples, and says which have levels.
    fn levels(&mut self, block: &Block<'_>, pair: &mut [Trial; 2]) -> [u8; 3] {
        let (at, n) = (block.at, block.n());
        let depth = self.pic.shape.depth;
        let [luma_q, chroma_q] = self.quantisers(false);
        let trial = &mut pair[1];
        if let (Some(source), Some(pred)) = (self.pic.source.planes.first(), trial.recon.first()) {
            let s = &mut self.row.scratch;
            residual(
                source.lines_from(at[0], at[1]),
                pred,
                n,
                &mut s.work.residual,
            );
            trial.worst = worst(&s.work.residual, n, depth == 8);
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
            let s = &mut self.row.scratch;
            for (unit, [dx, dy]) in units.iter().enumerate() {
                let (x, y) = (dx * size, dy * size);
                let lines = source.lines_from(at[0] + x, at[1] + y);
                let levels = levels
                    .get_mut(unit * (1024 >> (2 * shift))..)
                    .unwrap_or_default();
                let coded = if size == n {
                    transform_block(lines, size, quantiser, recon, levels, &mut s.work)
                } else {
                    // A quarter of the block, taken out and put back.
                    let part = recon.chunks_exact_mut(n).skip(y).take(size);
                    for (to, from) in s.block.chunks_exact_mut(size).zip(part) {
                        to.copy_from_slice(from.get(x..x + size).unwrap_or_default());
                    }
                    let coded =
                        transform_block(lines, size, quantiser, &mut s.block, levels, &mut s.work);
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
            merge(&lists, &cell, &past, at, n, usize::from(MERGE_MOST))
        };
        // Each candidate that differs from those before it, skipped; the best one's index.
        let mut best = None;
        for (index, motion) in candidates.iter().enumerate() {
            if !within(motion) || candidates.iter().take(index).any(|m| m == motion) {
                continue;
            }
            self.predict(at, n, motion, &mut pair[1].recon);
            pair[1].cu = Cu {
                log2: block.log2 as u8,
                pred: Pred::Skip { index: index as u8 },
                motion: *motion,
                cbf: [0; 3],
                ..Cu::NONE
            };
            let error = self.error(at, n, &pair[1].recon);
            self.price(block, error, pair);
            if pair[0].cu.pred == (Pred::Skip { index: index as u8 }) {
                best = Some(index);
            }
        }
        if let Some(index) = best {
            // The same prediction with levels.
            let [skipped, trial] = pair;
            trial.recon.clone_from(&skipped.recon);
            let motion = skipped.cu.motion;
            if !self.with_levels(block, Pred::Merge { index: index as u8 }, motion, pair) {
                // A neighbour's motion leaves nothing to code: no vector is searched for.
                return;
            }
            // The skipped unit has the same prediction.
            let [first, second] = pair;
            if first.cu.pred == (Pred::Skip { index: index as u8 }) {
                first.worst = second.worst;
            }
        }
        let Some((pred, motion)) = self.searched(block, &candidates, &reach) else {
            return;
        };
        self.predict(at, n, &motion, &mut pair[1].recon);
        self.with_levels(block, pred, motion, pair);
    }

    /// Prices the trial second in `pair`, which holds `block`'s prediction by `motion`, coded
    /// as `pred` with what the prediction leaves. Says whether that is anything, if a merged
    /// unit is asked for.
    fn with_levels(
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
    /// motion: `candidates`' vectors are where the search starts.
    fn searched(
        &mut self,
        block: &Block<'_>,
        candidates: &[Motion],
        reach: &Reach,
    ) -> Option<(Pred, Motion)> {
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
            let mv = self.vector_for((at, n), list, first, &starts, reach);
            // With one list there is nothing to weigh the vector against.
            let left = if count == 1 {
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
            let motion = Motion {
                mv: [first.mv, second.mv],
                refs: [0, 0],
            };
            let left = self.left_by_both(at, n, &motion);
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
        Some((pred, motion))
    }

    /// What the mean of the luma predictions by both of `motion`'s vectors leaves of the block
    /// of `n` samples at `at`, after a Hadamard transform.
    fn left_by_both(&mut self, at: [usize; 2], n: usize, motion: &Motion) -> u32 {
        let depth = self.pic.shape.depth;
        let s = &mut self.row.scratch;
        for (list, fine) in s.fine.iter_mut().enumerate() {
            let Some(reference) = self.refs.get(list).copied().flatten() else {
                return u32::MAX;
            };
            let from = From {
                reference,
                plane: 0,
                depth,
            };
            let mv = motion.mv.get(list).copied().unwrap_or_default();
            from.predict(at, mv, [n, n], &mut s.lines, fine);
        }
        let [first, second] = &s.fine;
        two(first, second, depth, &mut s.block);
        let Some(source) = self.pic.source.planes.first() else {
            return u32::MAX;
        };
        residual(
            source.lines_from(at[0], at[1]),
            &s.block,
            n,
            &mut s.work.residual,
        );
        satd(&s.work.residual, n, depth == 8)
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
