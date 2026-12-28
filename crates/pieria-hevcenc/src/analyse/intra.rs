//! Trying to code a block from its own picture: luma's mode by what each leaves after a
//! Hadamard transform, then the best few in full.

use super::{Block, Coding};
use crate::cu::{Cu, Motion, Pred};
use crate::intra::{DC, Edge, PLANAR, chroma_mode};
use crate::pixels::{residual, satd};
use crate::sample::Sample;
use crate::trial::{Trial, quantisers, transform_block};

/// How many modes are tried in full.
const FULL: usize = 2;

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
        let lambda = self.pic.lambda;
        let work = &mut self.row.scratch;
        let mut rough = |mode: u8| -> u64 {
            let from = if Edge::smooths(n, mode) {
                &smooth
            } else {
                &edge
            };
            from.predict(mode, (true, depth), &mut work.block);
            let lines = source.lines_from(at[0], at[1]);
            residual(lines, &work.block, n, &mut work.work.residual);
            let bits = if likely.contains(&mode) { 2 } else { 6 };
            lambda.search(satd(&work.work.residual, n, depth == 8), bits)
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
        for mode in [PLANAR, DC, 2, 6, 10, 14, 18, 22, 26, 30, 34] {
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
        // In full: the best two in a key picture, and the best where there are other ways.
        for (cost, mode) in best.into_iter().take(if key { FULL } else { 1 }) {
            if cost != u64::MAX {
                self.intra_trial(block, mode, [&edge, &smooth], pair);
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
        let [luma_q, chroma_q] = quantisers(self.pic.header.qp, depth, true);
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
            let work = &mut self.row.scratch.work;
            let coded = transform_block(lines, n, quantiser, recon, levels, work);
            if let Some(c) = cbf.get_mut(p) {
                *c = u8::from(coded);
            }
        }
        trial.worst = u32::MAX;
        trial.cu = Cu {
            log2: block.log2 as u8,
            pred: Pred::Intra { luma: mode, chroma },
            motion: Motion::NONE,
            cbf,
        };
        let error = self.error(at, n, &pair[1].recon);
        self.price(block, error, pair);
    }
}
