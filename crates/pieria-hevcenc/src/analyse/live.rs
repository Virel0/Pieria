//! Choosing how a block is coded in a stream made as fast as it is played: by what predictions
//! leave after a Hadamard transform, with the best of them alone coded in full.

use super::{Block, Coding};
use crate::cu::{Cell, Cu, Motion, Mv, Pred};
use crate::inter::Reach;
use crate::mvpred::merge;
use crate::params::merge_most;
use crate::pixels::{Lines, left};
use crate::sample::Sample;
use crate::trial::Trial;

mod search;

/// How many merge candidates are looked at.
const MERGED: usize = 2;

/// How much the worst 8x8 of a prediction leaves, in 256ths of what a bit is worth, where no vector
/// is searched for beside the best merge candidate, with the stream's haste on top.
const FOUND: u64 = 24;

/// The same where a merge candidate is taken without a look at the next and a unit without levels
/// isn't tried with them too: at least, and how much under the haste.
const TAKEN: u64 = 8;

/// A way to predict a block from other pictures.
#[derive(Debug, Clone, Copy)]
struct Way {
    pred: Pred,
    motion: Motion,
    /// What it leaves, and its worst 8x8.
    left: [u32; 2],
    cost: u64,
}

impl<T: Sample> Coding<'_, T> {
    /// Tries the ways to code `block` of a predicted picture as one unit, and leaves the best of
    /// those tried first in `pair`.
    pub(super) fn live(&mut self, block: &Block<'_>, pair: &mut [Trial; 2]) {
        // A block of 64 may find none, and then what the last one left mustn't count for it.
        [pair[0].left, pair[0].worst] = [u32::MAX; 2];
        self.live_inter(block, pair);
        if block.log2 <= 5 && !self.settled(&pair[0]) && self.may_be_own(block) {
            self.intra(block, pair);
        }
    }

    /// Whether the worst 8x8 of a prediction leaves under `by` 256ths of what a bit is worth.
    fn within(&self, worst: u32, by: u64) -> bool {
        u64::from(worst) * 256 < by * self.lambda.motion
    }

    /// Whether it leaves so little that nothing better is worth a look ([`TAKEN`]).
    fn taken(&self, worst: u32) -> bool {
        let by = self.pic.shape.haste.saturating_sub(TAKEN);
        self.within(worst, by.max(TAKEN))
    }

    /// Whether the look ahead has any part of the block predicted hardly better from the picture
    /// before than from the samples around it, or hasn't looked at it, as at a picture's edge.
    fn may_be_own(&self, block: &Block<'_>) -> bool {
        let across = self.pic.shape.coded[0] / 16;
        let [columns, mut lines] = block.at.map(|v| v / 16..(v + block.n()).div_ceil(16));
        lines.any(|y| {
            columns.clone().any(|x| {
                let own = self.pic.own.get(y * across + x).filter(|_| x < across);
                own.is_none_or(|&own| own)
            })
        })
    }

    /// What the prediction `luma` leaves of the block, and its worst 8x8.
    fn left_of(&self, block: &Block<'_>, luma: &[u16]) -> [u32; 2] {
        let Some(source) = self.pic.source.planes.first() else {
            return [u32::MAX; 2];
        };
        let pred = Lines::from(luma, block.n(), [0; 2]);
        left(source.block(block.at), [pred; 2], block.n())
    }

    /// The best way to predict `block` from other pictures, coded without levels and with them:
    /// the one that costs less is first in `pair`.
    fn live_inter(&mut self, block: &Block<'_>, pair: &mut [Trial; 2]) {
        let (at, n) = (block.at, block.n());
        let reach = Reach::new(at, n, self.pic.shape.coded[0], self.ready);
        let candidates = {
            let row = &*self.row;
            let cell = |x: isize, y: isize| -> Cell { row.cell(x, y) };
            let past = |list: usize| self.past(list, at, n);
            let most = usize::from(merge_most(false));
            merge(&self.pic.lists, &cell, &past, at, n, most)
        };
        let mut best = self.merged(block, &candidates, &reach, pair);
        let found = FOUND + self.pic.shape.haste;
        let settled = best.is_some_and(|b| self.within(b.left[1], found));
        if !settled {
            // Units of 64 are only merged, and only where that is good.
            if block.log2 == 6 {
                return;
            }
            let found = self.live_search(block, &candidates, &reach);
            if let Some(way) = found.filter(|way| best.is_none_or(|b| way.cost < b.cost)) {
                self.mix(0, n, &way.motion, &mut pair[1].recon[0]);
                // In a fade the search went by a source without it.
                let faded = self.pic.header.fade().is_some();
                let left = if faded {
                    self.left_of(block, &pair[1].recon[0])
                } else {
                    way.left
                };
                best = Some(Way { left, ..way });
            }
        }
        let Some(way) = best else {
            return;
        };
        self.predict((at, n), &way.motion, &mut pair[1].recon, 1..3);
        [pair[1].left, pair[1].worst] = way.left;
        if let Pred::Merge { index } = way.pred {
            pair[1].cu = Cu {
                log2: block.log2 as u8,
                pred: Pred::Skip { index },
                motion: way.motion,
                cbf: [0; 3],
                ..Cu::NONE
            };
            let error = self.squares(at, n, &pair[1].recon, 0..3);
            self.price(block, self.scaled(error), pair);
            if self.taken(way.left[1]) {
                return;
            }
            let [skipped, trial] = &mut *pair;
            for (p, (to, from)) in trial.recon.iter_mut().zip(&skipped.recon).enumerate() {
                let count = if p == 0 { n * n } else { n * n / 4 };
                if let (Some(to), Some(from)) = (to.get_mut(..count), from.get(..count)) {
                    to.copy_from_slice(from);
                }
            }
            [trial.left, trial.worst] = way.left;
        }
        self.with_levels(block, way.pred, way.motion, pair);
        [pair[0].left, pair[0].worst] = way.left;
    }

    /// The best of the first merge `candidates`, whose luma stays second in `pair`.
    fn merged(
        &mut self,
        block: &Block<'_>,
        candidates: &[Motion],
        reach: &Reach,
        pair: &mut [Trial; 2],
    ) -> Option<Way> {
        let mut best: Option<Way> = None;
        for (index, motion) in candidates.iter().enumerate().take(MERGED) {
            let held = |(l, mv): (usize, &Mv)| !motion.uses(l) || reach.holds(*mv);
            let seen = candidates.iter().take(index).any(|m| m == motion);
            if seen || !motion.mv.iter().enumerate().all(held) {
                continue;
            }
            let [kept, trial] = &mut *pair;
            self.predict((block.at, block.n()), motion, &mut trial.recon, 0..1);
            let left = self.left_of(block, &trial.recon[0]);
            let cost = self.lambda.search(left[0], index as u32 + 1);
            if best.is_none_or(|b| cost < b.cost) {
                best = Some(Way {
                    pred: Pred::Merge { index: index as u8 },
                    motion: *motion,
                    left,
                    cost,
                });
                std::mem::swap(&mut kept.recon[0], &mut trial.recon[0]);
                if self.taken(left[1]) {
                    break;
                }
            }
        }
        if best.is_some() {
            let [kept, trial] = pair;
            std::mem::swap(&mut kept.recon[0], &mut trial.recon[0]);
        }
        best
    }
}
