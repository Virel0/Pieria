//! The intra blocks of a full search: a block's luma mode is picked among those that predict
//! it best by the sum of absolute differences, with each of the transform types its size
//! allows; its chroma mode likewise, with the transform type the mode implies.

use super::{Search, Trial, block, empty};
use crate::frame::{Block, Node};
use crate::predict::{Edges, Place, edges, predict};
use crate::simd;
use crate::tables::{MODE_TO_TXFM, in_intra_set, mode, tx_type};

impl Search<'_> {
    /// Codes the square at `r`, `c` as an intra block.
    pub(super) fn intra_leaf(&mut self, r: usize, c: usize, bsl: u32) -> (Node, f64) {
        let (y_mode, tx_type, luma, luma_cost) = self.luma(r, c, bsl);
        let (uv_mode, u, v, chroma_cost) = self.chroma(r, c, bsl, None);
        let skip = [&luma, &u, &v].iter().all(|l| l.iter().all(|&x| x == 0));
        let block = Block {
            r,
            c,
            bsl,
            y_mode,
            uv_mode,
            tx_type,
            skip,
            levels: [luma, u, v],
            inter: None,
            second: Default::default(),
        };
        self.frame.grid.store(&block);
        (
            Node::Block(Box::new(block)),
            luma_cost + chroma_cost + self.lambda,
        )
    }

    fn luma(&mut self, r: usize, c: usize, bsl: u32) -> (u8, u8, Vec<i32>, f64) {
        let tx = bsl as usize;
        let log2 = bsl + 2;
        let (x, y) = (c * 4, r * 4);
        let place = self.place(0, x, y, log2, r, c);
        let e = edges(&self.frame.recon[0], &place);
        let source = block(&self.frame.source[0], x, y, 1 << log2);
        let kinds: &[u8] = if tx == 3 {
            &[tx_type::DCT_DCT]
        } else {
            &[
                tx_type::DCT_DCT,
                tx_type::ADST_DCT,
                tx_type::DCT_ADST,
                tx_type::ADST_ADST,
            ]
        };
        let mut best: Option<(u8, u8, Trial)> = None;
        // Every mode with every type, or each mode with the DCT and the best with the rest.
        let (first, rest) = if self.effort.all_kinds {
            (kinds, &[][..])
        } else {
            kinds.split_at(1)
        };
        // [`crate::Preset::LIVE`] keeps the DCT: the other types measured not worth their
        // time there (`docs/decisions/av1-encoder.md`).
        let rest = if self.effort.live { &[][..] } else { rest };
        for m in self.candidates(&[(&e, &source)], &place) {
            let mut pred = vec![0; source.len()];
            predict(&e, &place, m, 0, &mut pred);
            for &kind in first {
                let mut trial = self.trial(0, x, y, tx, kind, &pred, &source);
                trial.cost += self.lambda * mode_bits(m);
                if best.as_ref().is_none_or(|(_, _, b)| trial.cost < b.cost) {
                    best = Some((m, kind, trial));
                }
            }
        }
        if let (Some((m, _, _)), false) = (best.as_ref(), rest.is_empty()) {
            let m = *m;
            let mut pred = vec![0; source.len()];
            predict(&e, &place, m, 0, &mut pred);
            for &kind in rest {
                let mut trial = self.trial(0, x, y, tx, kind, &pred, &source);
                trial.cost += self.lambda * mode_bits(m);
                if best.as_ref().is_none_or(|(_, _, b)| trial.cost < b.cost) {
                    best = Some((m, kind, trial));
                }
            }
        }
        let (m, kind, trial) = best.unwrap_or((mode::DC, tx_type::DCT_DCT, empty()));
        self.apply(0, x, y, 1 << log2, &trial.recon);
        self.mark(0, r, c, 1 << (log2 - 2));
        (m, kind, trial.levels, trial.cost)
    }

    /// Codes the chroma of the block at `r`, `c` with `only` that mode, or with the best of
    /// those nearest both planes.
    pub(super) fn chroma(
        &mut self,
        r: usize,
        c: usize,
        bsl: u32,
        only: Option<u8>,
    ) -> (u8, Vec<i32>, Vec<i32>, f64) {
        let tx = bsl as usize - 1;
        let log2 = bsl + 1;
        let (x, y) = (c * 2, r * 2);
        let place = self.place(1, x, y, log2, r, c);
        let eu = edges(&self.frame.recon[1], &place);
        let ev = edges(&self.frame.recon[2], &place);
        let su = block(&self.frame.source[1], x, y, 1 << log2);
        let sv = block(&self.frame.source[2], x, y, 1 << log2);
        let set = if tx >= 2 { 2 } else { 1 };
        let mut best: Option<(u8, Trial, Trial)> = None;
        let modes = match only {
            Some(m) => vec![m],
            None => self.candidates(&[(&eu, &su), (&ev, &sv)], &place),
        };
        for m in modes {
            let kind = MODE_TO_TXFM.get(usize::from(m)).copied().unwrap_or(0);
            let kind = if in_intra_set(set, kind) {
                kind
            } else {
                tx_type::DCT_DCT
            };
            let mut pred = vec![0; su.len()];
            predict(&eu, &place, m, 0, &mut pred);
            let tu = self.trial(1, x, y, tx, kind, &pred, &su);
            predict(&ev, &place, m, 0, &mut pred);
            let tv = self.trial(2, x, y, tx, kind, &pred, &sv);
            let cost = tu.cost + tv.cost + self.lambda * mode_bits(m);
            if best
                .as_ref()
                .is_none_or(|(_, bu, bv)| cost < bu.cost + bv.cost)
            {
                let tu = Trial {
                    cost: cost - tv.cost,
                    ..tu
                };
                best = Some((m, tu, tv));
            }
        }
        let (m, tu, tv) = best.unwrap_or((mode::DC, empty(), empty()));
        for (plane, t) in [(1, &tu), (2, &tv)] {
            self.apply(plane, x, y, 1 << log2, &t.recon);
            self.mark(plane, r, c, 1 << (log2 - 2));
        }
        let cost = tu.cost + tv.cost;
        (m, tu.levels, tv.levels, cost)
    }

    /// The modes that predict the blocks `blocks` (edges and source) best, by the sum of
    /// absolute differences and a guess at their cost in bits.
    fn candidates(&self, blocks: &[(&Edges, &Vec<u16>)], place: &Place) -> Vec<u8> {
        let mut scored: Vec<(f64, u8)> = Vec::with_capacity(usize::from(mode::COUNT));
        let mut pred = vec![0; blocks.first().map_or(0, |b| b.1.len())];
        for m in 0..mode::COUNT {
            let mut sad = 0.0;
            for (e, source) in blocks {
                predict(e, place, m, 0, &mut pred);
                // A sum of integers well under 2^53: the same in any order.
                sad += f64::from(simd::rows::sad(simd::level(), source, &pred));
            }
            scored.push((sad + self.lambda.sqrt() * mode_bits(m), m));
        }
        scored.sort_by(|a, b| a.0.total_cmp(&b.0));
        scored
            .into_iter()
            .take(self.effort.intra_modes)
            .map(|(_, m)| m)
            .collect()
    }
}

/// A guess at the bits a mode takes.
pub(super) fn mode_bits(m: u8) -> f64 {
    match m {
        mode::DC => 1.5,
        mode::V | mode::H | mode::SMOOTH | mode::PAETH => 3.5,
        _ => 5.0,
    }
}
