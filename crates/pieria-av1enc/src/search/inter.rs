//! The inter blocks of an inter frame. A block's candidates are the vectors the motion vector
//! stack offers (`NEARESTMV`, `NEARMV` at each index the stack can code, `GLOBALMV`) and the
//! motion search's (`NEWMV`, from the stack entry whose difference costs least). Each distinct
//! vector is tried in full: predicted as the decoder will (7.11.3), then coded without
//! residual (`skip`) and with it, with the transform types the size allows, by squared error
//! plus the multiplier times a guess at the bits. The cheapest wins, against the best intra block where
//! one is allowed; a 64 × 64 square is only ever an inter block without residual.

use super::{LIVE_SKIP, Search, Trial, block};
use crate::frame::{ALLOW_HIGH_PRECISION_MV, Block, Inter, Node, inter_mode};
use crate::inter::{Reference, predict_in};
use crate::lean::left::{self, Left};
use crate::motion::{self, Target};
use crate::mvcode;
use crate::mvstack::{self, Stack};
use crate::quant::estimate_bits;
use crate::tables::{inter_chroma_tx_type, tx_type};

/// A guess at the bits of `is_inter` and the reference frame of an inter block.
pub(crate) const INTER_BITS: f64 = 1.0;
/// A guess at the bits of `is_inter` for an intra block, which inter frames rarely hold.
pub(super) const INTRA_BITS: f64 = 3.0;

/// An inter block, coded one way.
pub(super) struct Choice {
    inter: Inter,
    tx_type: u8,
    pub(super) skip: bool,
    levels: [Vec<i32>; 3],
    recon: [Vec<u16>; 3],
    pub(super) cost: f64,
}

/// What a candidate is predicted from and costs before its residual.
pub(crate) struct Candidate {
    pub(crate) inter: Inter,
    pub(crate) bits: f64,
}

impl Search<'_> {
    /// Codes the square at `r`, `c` of an inter frame as one block, inter or intra.
    pub(super) fn inter_frame_leaf(
        &mut self,
        r: usize,
        c: usize,
        bsl: u32,
        reference: &Reference<'_>,
    ) -> (Node, f64) {
        let choice = self.inter_choice(r, c, bsl, reference);
        let intra = bsl < 4 && (self.effort.intra_in_inter || !choice.skip);
        self.settle(r, c, bsl, choice, intra)
    }

    /// Codes the square at `r`, `c` as the inter block `choice`, or if `intra` as an intra
    /// block where that is cheaper.
    pub(super) fn settle(
        &mut self,
        r: usize,
        c: usize,
        bsl: u32,
        choice: Choice,
        intra: bool,
    ) -> (Node, f64) {
        if !intra {
            return self.apply_inter(r, c, bsl, choice);
        }
        let before = self.save(r, c, bsl);
        let (inter, inter_cost) = self.apply_inter(r, c, bsl, choice);
        let after = self.save(r, c, bsl);
        self.restore(&before);
        let (intra, intra_cost) = self.intra_leaf(r, c, bsl);
        let intra_cost = intra_cost + self.lambda * INTRA_BITS;
        if inter_cost <= intra_cost {
            self.restore(&after);
            (inter, inter_cost)
        } else {
            (intra, intra_cost)
        }
    }

    /// The cheapest way to code the square at `r`, `c` as an inter block.
    fn inter_choice(&mut self, r: usize, c: usize, bsl: u32, reference: &Reference<'_>) -> Choice {
        let grid = &self.frame.grid;
        let written = |r, c| grid.entry(r, c).written;
        let tile = self.frame.tile;
        let stack = mvstack::find_in(grid, written, tile, (r, c, bsl), ALLOW_HIGH_PRECISION_MV);
        let n = 4usize << bsl;
        let (x, y) = (c * 4, r * 4);
        let sources = [
            block(&self.frame.source[0], x, y, n),
            block(&self.frame.source[1], x / 2, y / 2, n / 2),
            block(&self.frame.source[2], x / 2, y / 2, n / 2),
        ];
        let mut candidates = self.inter_candidates(&stack, reference, &sources[0], x, y, n);
        candidates.sort_by(|a, b| a.bits.total_cmp(&b.bits));
        let mut tried: Vec<[i32; 2]> = Vec::with_capacity(candidates.len());
        let mut best: Option<(Choice, usize)> = None;
        let kinds = kinds(bsl as usize);
        // Every candidate with every type, or each with the DCT and the best with the rest.
        let (first, rest) = if self.effort.all_kinds {
            (kinds, &[][..])
        } else {
            kinds.split_at(1)
        };
        for (i, candidate) in candidates.iter().enumerate() {
            if tried.contains(&candidate.inter.mv) {
                continue;
            }
            tried.push(candidate.inter.mv);
            let choice = self.evaluate(candidate, (x, y, bsl), reference, &sources, (first, false));
            if best.as_ref().is_none_or(|(b, _)| choice.cost < b.cost) {
                best = Some((choice, i));
            }
        }
        if let (Some((b, i)), false) = (best.as_ref(), rest.is_empty())
            && let Some(candidate) = candidates.get(*i)
        {
            let choice = self.evaluate(candidate, (x, y, bsl), reference, &sources, (rest, false));
            if choice.cost < b.cost {
                best = Some((choice, *i));
            }
        }
        let best = best.map(|(b, _)| b);
        best.unwrap_or_else(|| Choice {
            inter: Inter {
                mode: inter_mode::GLOBALMV,
                ref_mv_idx: 0,
                mv: [0, 0],
            },
            tx_type: tx_type::DCT_DCT,
            skip: true,
            levels: Default::default(),
            recon: Default::default(),
            cost: f64::MAX,
        })
    }

    /// The vectors to try for the block at sample `x`, `y`, `n` square, with `stack` its
    /// motion vector stack and `source` its luma samples.
    fn inter_candidates(
        &self,
        stack: &Stack,
        reference: &Reference<'_>,
        source: &[u16],
        x: usize,
        y: usize,
        n: usize,
    ) -> Vec<Candidate> {
        let candidate = |mode, ref_mv_idx, bits| Candidate {
            inter: Inter {
                mode,
                ref_mv_idx,
                mv: stack.pred(mode, ref_mv_idx),
            },
            bits,
        };
        let mut out = vec![
            candidate(inter_mode::NEARESTMV, 0, 1.0),
            candidate(inter_mode::GLOBALMV, 0, 2.5),
        ];
        for idx in 1..=self.effort.near_mvs.min(3) {
            if idx == 1 || stack.found > idx {
                out.push(candidate(inter_mode::NEARMV, idx, 2.0 + idx as f64));
            }
        }
        let target = Target {
            source,
            x,
            y,
            n,
            frame: (self.frame.width, self.frame.height),
            bit_depth: self.frame.bit_depth,
        };
        let starts = [stack.mv(0), stack.mv(1), [0, 0]];
        let mv = motion::search_with(
            reference,
            &target,
            &starts,
            (
                self.lambda.sqrt(),
                self.effort.motion_step,
                self.effort.quarter_samples,
            ),
        );
        // RefMvIdx 0 always, and 1 and 2 where the stack holds more entries.
        let last = stack.found.clamp(1, 3) - 1;
        let new = (0..=last)
            .filter_map(|idx| {
                let pred = stack.pred(inter_mode::NEWMV, idx);
                let diff = [mv[0] - pred[0], mv[1] - pred[1]];
                let codable = diff
                    .iter()
                    .all(|&d| mvcode::codable(d, ALLOW_HIGH_PRECISION_MV));
                codable.then(|| (idx, 1.0 + idx as f64 + mvcode::estimate_bits(diff)))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((ref_mv_idx, bits)) = new {
            out.push(Candidate {
                inter: Inter {
                    mode: inter_mode::NEWMV,
                    ref_mv_idx,
                    mv,
                },
                bits,
            });
        }
        out
    }

    /// Codes the block at sample `x`, `y` of `sources` predicted as `candidate` says, the
    /// cheaper of without residual and with, its luma with each transform type of `kinds`;
    /// without residual if `kinds` is empty. If `luma`, the candidate's luma prediction is
    /// the one a refinement left ([`motion::refine_kept`]).
    pub(super) fn evaluate(
        &mut self,
        candidate: &Candidate,
        (x, y, bsl): (usize, usize, u32),
        reference: &Reference<'_>,
        sources: &[Vec<u16>; 3],
        (kinds, luma): (&[u8], bool),
    ) -> Choice {
        let n = 4usize << bsl;
        let bit_depth = self.frame.bit_depth;
        // In the vectors the last block's predictions were made in.
        let mut preds = std::mem::take(&mut self.scratch.preds);
        for (plane, out) in preds.iter_mut().enumerate() {
            if plane == 0 && luma {
                std::mem::swap(out, &mut self.scratch.inter.kept);
                continue;
            }
            let (side, sub) = if plane == 0 { (n, 0) } else { (n / 2, 1) };
            // The prediction writes every sample.
            out.resize(side * side, 0);
            let (at, mv) = ((plane, x >> sub, y >> sub), candidate.inter.mv);
            let room = &mut self.scratch.inter;
            predict_in(reference, at, (side, side), mv, bit_depth, out, room);
        }
        let mode_cost = self.lambda * (INTER_BITS + candidate.bits);
        let mut errors = [0.0; 3];
        for (p, (error, (pred, source))) in
            errors.iter_mut().zip(preds.iter().zip(sources)).enumerate()
        {
            let sub = usize::from(p > 0);
            *error = self.distortion(p, x >> sub, y >> sub, pred, source);
        }
        let live = self.effort.live;
        let favour = if live { self.lambda * LIVE_SKIP } else { 0.0 };
        let skip_cost = errors.iter().sum::<f64>() + mode_cost - favour;
        // Without residual the block is its prediction, and holds no levels: none is read
        // of a block that is skipped.
        let skipped = |preds| Choice {
            inter: candidate.inter,
            tx_type: tx_type::DCT_DCT,
            skip: true,
            levels: Default::default(),
            recon: preds,
            cost: skip_cost,
        };
        if bsl == 4 || !self.coefficients {
            return skipped(preds);
        }
        let tried = match live {
            true => self.tried_planes(&preds, sources, errors),
            false => Some([true; 3]),
        };
        let Some([try_y, try_u, try_v]) = tried else {
            return skipped(preds);
        };
        let tx = bsl as usize;
        let mut luma: Option<(u8, Trial)> = None;
        for &kind in kinds {
            let how = (kind, (!try_y).then_some(errors[0]));
            let trial = self.coded(0, (x, y, tx), how, &preds[0], &sources[0]);
            if luma.as_ref().is_none_or(|(_, b)| trial.cost < b.cost) {
                luma = Some((kind, trial));
            }
        }
        let Some((kind, luma)) = luma else {
            return skipped(preds);
        };
        // No trial costs less than nothing, so once those made cost what going without
        // residual does, the rest can't change that it wins.
        if luma.cost + mode_cost >= skip_cost {
            return skipped(preds);
        }
        let coded = luma.levels.iter().any(|&l| l != 0);
        let chroma_kind = inter_chroma_tx_type(kind, tx - 1, coded);
        let at = (x / 2, y / 2, tx - 1);
        let how = (chroma_kind, (!try_u).then_some(errors[1]));
        let u = self.coded(1, at, how, &preds[1], &sources[1]);
        if luma.cost + u.cost + mode_cost >= skip_cost {
            return skipped(preds);
        }
        let how = (chroma_kind, (!try_v).then_some(errors[2]));
        let v = self.coded(2, at, how, &preds[2], &sources[2]);
        let cost = luma.cost + u.cost + v.cost + mode_cost;
        if cost >= skip_cost {
            return skipped(preds);
        }
        let skip = [&luma, &u, &v]
            .iter()
            .all(|t| t.levels.iter().all(|&l| l == 0));
        Choice {
            inter: candidate.inter,
            tx_type: kind,
            skip,
            levels: [luma.levels, u.levels, v.levels],
            recon: [luma.recon, u.recon, v.recon],
            cost,
        }
    }

    /// The planes of the block predicted as `preds`, with the squared errors `errors`, that
    /// [`left::tried`] says to try a transform of; none if it goes without residual.
    fn tried_planes(
        &self,
        preds: &[Vec<u16>; 3],
        sources: &[Vec<u16>; 3],
        errors: [f64; 3],
    ) -> Option<[bool; 3]> {
        let mut leaves = [Left::default(); 3];
        let planes = preds.iter().zip(sources).zip(errors);
        for (left, ((pred, source), error)) in leaves.iter_mut().zip(planes) {
            let side = pred.len().isqrt();
            // `error` is over the samples in the frame alone.
            *left = Left::of((pred, side), (source, side), (side, side));
            left.error = error;
        }
        let quantizers = [&self.quantizer, &self.chroma.0];
        left::tried(&leaves, (quantizers, self.frame.bit_depth), 1.0)
    }

    /// The trial of `plane`'s transform block at `x`, `y`, `4 << tx` wide, with the
    /// transform `kind`; or if the prediction's squared error `without` is given, the block
    /// as its prediction, without a level.
    fn coded(
        &mut self,
        plane: usize,
        (x, y, tx): (usize, usize, usize),
        (kind, without): (u8, Option<f64>),
        pred: &[u16],
        source: &[u16],
    ) -> Trial {
        match without {
            None => self.trial(plane, x, y, tx, kind, pred, source),
            Some(error) => Trial {
                levels: vec![0; pred.len()],
                recon: pred.to_vec(),
                cost: error + self.lambda * estimate_bits(&[], tx, 0),
            },
        }
    }

    /// Puts `choice` for the square at `r`, `c` into the reconstruction and the grid.
    pub(super) fn apply_inter(
        &mut self,
        r: usize,
        c: usize,
        bsl: u32,
        choice: Choice,
    ) -> (Node, f64) {
        let n = 4usize << bsl;
        for (plane, recon) in choice.recon.iter().enumerate() {
            let sub = usize::from(plane > 0);
            self.apply(plane, (c * 4) >> sub, (r * 4) >> sub, n >> sub, recon);
            self.mark(plane, r, c, (1 << bsl) >> sub);
        }
        self.scratch.preds = choice.recon;
        let block = Block {
            r,
            c,
            bsl,
            y_mode: choice.inter.mode,
            uv_mode: 0,
            tx_type: choice.tx_type,
            skip: choice.skip,
            levels: choice.levels,
            inter: Some(choice.inter),
            second: Default::default(),
        };
        self.frame.grid.store(&block);
        (Node::Block(Box::new(block)), choice.cost)
    }
}

/// The luma transform types an inter block `4 << tx` wide may take: DCT or ADST each way up to
/// 16 × 16, DCT at 32 × 32.
fn kinds(tx: usize) -> &'static [u8] {
    if tx >= 3 {
        &[tx_type::DCT_DCT]
    } else {
        &[
            tx_type::DCT_DCT,
            tx_type::ADST_DCT,
            tx_type::DCT_ADST,
            tx_type::ADST_ADST,
        ]
    }
}
