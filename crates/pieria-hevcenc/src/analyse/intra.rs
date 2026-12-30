//! Trying to code a block from its own picture: luma's mode by what each leaves after a
//! Hadamard transform, then the best few in full.

use super::{Block, Coding};
use crate::cu::{Cu, Motion, Pred};
use crate::intra::{DC, Edge, PLANAR, chroma_mode};
use crate::pixels::{Lines, left};
use crate::sample::Sample;
use crate::syntax::scan_of;
use crate::tables::contexts::ctx;
use crate::trial::{Trial, transform_block};

/// How many modes are tried in full.
const FULL: usize = 2;
/// The picture's finest quantiser with which that many are in a stream held to a rate. Finer
/// ones are for higher rates, where a picture takes the longest and gains the least by it.
const FULL_FROM: i8 = 20;

/// How many eighths of the best way's cost the first intra mode may take for a second to be tried.
const NEAR: u64 = 9;

/// The modes the search starts with; and those of them that say whether it goes on where a
/// prediction from another picture is at hand, and the others.
const COARSE: &[u8] = &[PLANAR, DC, 2, 6, 10, 14, 18, 22, 26, 30, 34];
const FIRST: [u8; 4] = [PLANAR, DC, 10, 26];
const REST: &[u8] = &[2, 6, 14, 18, 22, 30, 34];

impl<T: Sample> Coding<'_, T> {
    /// Tries `block` as an intra unit, and leaves it first in `pair` if it costs the least.
    pub(super) fn intra(&mut self, block: &Block<'_>, pair: &mut [Trial; 2]) {
        let (at, n) = (block.at, block.n());
        let depth = self.pic.shape.depth;
        let edge = self.row.edge(0, at, n);
        let smooth = edge.smoothed(depth);
        let likely = self.row.near(at).likely;
        let Some(source) = self.pic.source.planes.first() else {
            return;
        };
        let lambda = self.lambda;
        let hurried = self.hurried();
        let work = &mut self.row.scratch;
        let mut rough = |mode: u8| -> u64 {
            let from = if Edge::smooths(n, mode) {
                &smooth
            } else {
                &edge
            };
            from.predict(mode, (true, depth), &mut work.block);
            let block = Lines::from(&work.block, n, [0; 2]);
            let bits = if likely.contains(&mode) { 2 } else { 6 };
            lambda.search(left(source.block(at), [block; 2], n)[0], bits)
        };
        // The best few: the cost, then the mode.
        let mut best = [(u64::MAX, DC); FULL];
        let mut tried = 0u64;
        let mut consider = |mode: u8, best: &mut [(u64, u8); FULL]| {
            if !(0..=34).contains(&mode) || tried >> mode & 1 != 0 {
                return;
            }
            tried |= 1 << mode;
            let mut entry = (rough(mode), mode);
            for slot in best.iter_mut() {
                if entry.0 < slot.0 {
                    std::mem::swap(slot, &mut entry);
                }
            }
        };
        let key = self.pic.header.kind == crate::params::Kind::I;
        let shape = &self.pic.shape;
        // What the prediction from another picture leaves, to be weighed against.
        let other = (shape.careful && !key && pair[0].cost != u64::MAX)
            .then(|| lambda.search(pair[0].left, 4));
        // In a hurry or live, four modes say whether the others can win.
        let modes = if let Some(other) = other.filter(|_| hurried || shape.live) {
            for mode in FIRST {
                consider(mode, &mut best);
            }
            if best[0].0 > other.saturating_mul(5) / 4 {
                return;
            }
            REST
        } else {
            COARSE
        };
        for &mode in modes {
            consider(mode, &mut best);
        }
        for mode in likely {
            consider(mode, &mut best);
        }
        for step in [2, 1] {
            let (_, around) = best[0];
            if around >= 2 {
                consider(around.saturating_sub(step).max(2), &mut best);
                consider((around + step).min(34), &mut best);
            }
        }
        let shape = &self.pic.shape;
        let coarse = shape.careful && self.pic.header.qp >= FULL_FROM;
        let two = !shape.live && (key || shape.thorough || coarse);
        // In full: the best two in a key picture, a thorough stream or a careful one's coarser
        // pictures, and else, or in a live one, the best.
        // None is where the best leaves far more than the prediction from another picture.
        if other.is_some_and(|other| best[0].0 > other.saturating_mul(3) / 2) {
            return;
        }
        for (cost, mode) in best.into_iter().take(if two { FULL } else { 1 }) {
            if cost != u64::MAX {
                self.intra_trial(block, mode, [&edge, &smooth], pair);
            }
            // In a predicted picture a second mode is for where the first is near the best.
            let won = matches!(pair[0].cu.pred, Pred::Intra { .. });
            if !key && !won && 8 * (pair[1].cost >> 8) > NEAR * (pair[0].cost >> 8) {
                break;
            }
        }
    }

    /// Codes `block` in luma mode `mode`, with the samples around it as they are and
    /// smoothed, and chroma in the same mode.
    fn intra_trial(
        &mut self,
        block: &Block<'_>,
        mode: u8,
        edges: [&Edge; 2],
        pair: &mut [Trial; 2],
    ) {
        let (at, n) = (block.at, block.n());
        let depth = self.pic.shape.depth;
        let [luma_q, chroma_q] = self.quantisers(true);
        let chroma = 4;
        let trial = &mut pair[1];
        let mut cbf = [0u8; 3];
        for p in 0..3 {
            let shift = usize::from(p > 0);
            let (at, n) = (at.map(|v| v >> shift), n >> shift);
            let (Some(source), Some(recon), Some(levels)) = (
                self.pic.source.planes.get(p),
                trial.recon.get_mut(p),
                trial.levels.get_mut(p),
            ) else {
                return;
            };
            if p == 0 {
                let [edge, smooth] = edges;
                let from = if Edge::smooths(n, mode) { smooth } else { edge };
                from.predict(mode, (true, depth), recon);
            } else {
                let edge = self.row.edge(p, at, n);
                edge.predict(chroma_mode(mode, chroma), (false, depth), recon);
            }
            let quantiser = if p == 0 { &luma_q } else { &chroma_q };
            let lines = source.lines_from(at[0], at[1]);
            let own = if p == 0 {
                mode
            } else {
                chroma_mode(mode, chroma)
            };
            let scan = scan_of((block.log2 == 3).then_some(own));
            let flag = if p == 0 {
                ctx::CBF_LUMA + 1
            } else {
                ctx::CBF_CHROMA
            };
            let weigh = self.weigh(block.contexts, p, scan, flag);
            let work = &mut self.row.scratch.work;
            let coded = transform_block(lines, n, quantiser, recon, levels, work, weigh);
            if let Some(c) = cbf.get_mut(p) {
                *c = u8::from(coded);
            }
        }
        trial.worst = u32::MAX;
        trial.left = u32::MAX;
        trial.cu = Cu {
            log2: block.log2 as u8,
            pred: Pred::Intra { luma: mode, chroma },
            motion: Motion::NONE,
            cbf,
            ..Cu::NONE
        };
        let error = self.error(at, n, &pair[1].recon);
        self.price(block, error, pair);
    }
}
