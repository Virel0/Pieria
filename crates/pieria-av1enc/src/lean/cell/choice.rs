//! A block of the fast search coded: predicted as the decoder will, then the cheaper of
//! without residual and with it.

use super::Search;
use crate::frame::{Block, Inter, Node, Refs, Second};
use crate::lean::left::{self, Left};
use crate::lean::predict::{average, predict, predict_wide};
use crate::lean::sample::{Sample, copy_line};
use crate::lean::trial::{Tried, trial};
use crate::quant::estimate_bits;
use crate::search::inter::Candidate;
use crate::search::{INTER_BITS, LIVE_SKIP};
use crate::tables::tx_type;

/// An inter block, coded one way: its samples are the work's predictions if it is
/// `skipped`, else its reconstructions with their residuals, and its levels the work's.
pub(super) struct Choice {
    inter: Inter,
    /// Which frames it predicts from, and its second vector.
    second: Second,
    /// Whether it goes without residual, none having been kept.
    skipped: bool,
    /// `skip`: no plane has a level.
    pub(super) skip: bool,
    /// How many rows of each plane's levels hold any, from the first.
    rows: [usize; 3],
    pub(super) cost: f64,
}

impl<T: Sample> Search<'_, '_, T> {
    /// How many columns and rows of the block `side` wide at `x`, `y` of `plane` lie in
    /// the frame.
    fn shown(&self, plane: usize, (x, y): (usize, usize), side: usize) -> (usize, usize) {
        let dims = self.cell.dims;
        let (w, h) = match plane {
            0 => (dims.width, dims.height),
            _ => (dims.width.div_ceil(2), dims.height.div_ceil(2)),
        };
        (w.saturating_sub(x).min(side), h.saturating_sub(y).min(side))
    }

    /// Predicts the block at luma sample `x`, `y` moved by `inter`'s vector into the
    /// work's predictions, the luma one being the one a refinement kept if `luma`; and
    /// what it leaves of each.
    fn predicted(
        &mut self,
        inter: (&Inter, Second),
        at: (usize, usize, u32),
        luma: bool,
    ) -> [Left; 3] {
        crate::simd::wider(
            #[inline(always)]
            || self.predicted_plain(inter, at, luma),
        )
    }

    /// [`Search::predicted`], to be compiled for the instructions of its caller.
    #[inline(always)]
    fn predicted_plain(
        &mut self,
        (inter, second): (&Inter, Second),
        (x, y, bsl): (usize, usize, u32),
        luma: bool,
    ) -> [Left; 3] {
        let n = 4usize << bsl;
        let mut leaves = [Left::default(); 3];
        for (plane, leaves) in leaves.iter_mut().enumerate() {
            let sub = plane.min(1);
            let (side, at) = (n >> sub, (x >> sub, y >> sub));
            let shown = self.shown(plane, at, side);
            let cell = &mut *self.cell;
            let back = cell
                .back
                .as_ref()
                .and_then(|b| b.reference.planes.get(plane));
            let (Some(last), Some(pred)) = (
                cell.reference.planes.get(plane),
                cell.work.preds.get_mut(plane),
            ) else {
                continue;
            };
            let reference = match (second.refs, back) {
                (Refs::Back, Some(back)) => back,
                _ => last,
            };
            if let (Refs::Both, Some(back), Some(pred)) =
                (second.refs, back, pred.get_mut(..side * side))
            {
                let at = (plane, at.0, at.1);
                let [a, b] = &mut cell.work.wide;
                let passes = &mut cell.work.passes;
                predict_wide(last, at, (side, side), inter.mv, a, passes);
                predict_wide(back, at, (side, side), second.mv, b, passes);
                average(a, b, pred);
            } else if plane == 0 && luma {
                std::mem::swap(pred, &mut cell.work.tried.kept);
            } else if let Some(pred) = pred.get_mut(..side * side) {
                let at = (plane, at.0, at.1);
                predict(
                    reference,
                    at,
                    (side, side),
                    inter.mv,
                    pred,
                    &mut cell.work.passes,
                );
            }
            let pred = pred.get(..side * side).unwrap_or(&[]);
            let source = cell.source.from(plane, at.0, at.1);
            *leaves = Left::of((pred, side), source, shown);
        }
        leaves
    }

    /// Codes the luma block at sample `x`, `y`, and its chroma, predicted as `candidate`
    /// says: without residual, or if that leaves enough ([`left::tried`]) the cheaper of
    /// that and with it. If `luma`, the luma prediction is the one a refinement kept.
    pub(super) fn evaluate(
        &mut self,
        candidate: &Candidate,
        second: Second,
        (x, y, bsl): (usize, usize, u32),
        luma: bool,
    ) -> Choice {
        let lambda = self.cell.tools.lambda;
        let mode_cost = lambda * (INTER_BITS + candidate.bits);
        let leaves = self.predicted((&candidate.inter, second), (x, y, bsl), luma);
        let [y_error, u_error, v_error] = leaves.map(|left| left.error);
        let skip_cost = y_error + u_error + v_error + mode_cost - lambda * LIVE_SKIP;
        let skipped = Choice {
            inter: candidate.inter,
            second,
            skipped: true,
            skip: true,
            rows: [0; 3],
            cost: skip_cost,
        };
        if bsl == 4 || !self.cell.coefficients {
            return skipped;
        }
        let quantizers = [&self.cell.tools.luma.0, &self.cell.tools.chroma.0];
        let Some([try_y, try_u, try_v]) =
            left::tried(&leaves, (quantizers, T::DEPTH), self.cell.bounds.spare)
        else {
            return skipped;
        };
        // No trial costs less than nothing, so once those made cost what going without
        // residual does, the rest can't change that it wins.
        let mut trials = [Tried::default(); 3];
        let [a, b, c] = &mut trials;
        *a = self.coded(0, (x, y, bsl), (try_y, y_error));
        let mut kept = a.cost + mode_cost < skip_cost;
        if kept {
            *b = self.coded(1, (x, y, bsl), (try_u, u_error));
            kept = a.cost + b.cost + mode_cost < skip_cost;
        }
        if kept {
            *c = self.coded(2, (x, y, bsl), (try_v, v_error));
        }
        let cost = a.cost + b.cost + c.cost + mode_cost;
        if !kept || cost >= skip_cost {
            self.clear(&trials, bsl);
            return skipped;
        }
        Choice {
            inter: candidate.inter,
            second,
            skipped: false,
            skip: trials.iter().all(|t| t.end == 0),
            rows: trials.map(|t| t.rows),
            cost,
        }
    }

    /// `plane`'s transform block of the block at luma sample `x`, `y`: its trial if `tried`,
    /// else its prediction, whose squared error is `error`, without a level.
    fn coded(
        &mut self,
        plane: usize,
        at: (usize, usize, u32),
        (tried, error): (bool, f64),
    ) -> Tried {
        if tried {
            return self.trial(plane, at);
        }
        let side = (4usize << at.2) >> plane.min(1);
        let work = &mut *self.cell.work;
        if let (Some(pred), Some(coded)) = (work.preds.get(plane), work.coded.get_mut(plane)) {
            let pred = pred.get(..side * side).unwrap_or(&[]);
            if let Some(coded) = coded.get_mut(..pred.len()) {
                coded.copy_from_slice(pred);
            }
        }
        Tried {
            cost: error + self.cell.tools.lambda * estimate_bits(&[], 0, 0),
            end: 0,
            rows: 0,
        }
    }

    /// The trial of `plane`'s transform block of the block at luma sample `x`, `y`.
    fn trial(&mut self, plane: usize, (x, y, bsl): (usize, usize, u32)) -> Tried {
        let sub = plane.min(1);
        let (tx, at) = (bsl as usize - sub, (x >> sub, y >> sub));
        let side = 4usize << tx;
        let shown = self.shown(plane, at, side);
        let cell = &mut *self.cell;
        let source = cell.source.from(plane, at.0, at.1);
        let work = &mut *cell.work;
        let (Some(pred), Some(levels), Some(recon)) = (
            work.preds.get(plane).and_then(|p| p.get(..side * side)),
            work.levels
                .get_mut(plane)
                .and_then(|l| l.get_mut(..side * side)),
            work.coded
                .get_mut(plane)
                .and_then(|r| r.get_mut(..side * side)),
        ) else {
            return Tried::default();
        };
        let block = (source, pred);
        trial(
            &cell.tools,
            block,
            (plane, tx, shown),
            (levels, recon),
            &mut work.room,
        )
    }

    /// Puts zeros back where `trials` of a block left levels.
    fn clear(&mut self, trials: &[Tried; 3], bsl: u32) {
        let made = trials.iter().zip(&mut self.cell.work.levels);
        for (plane, (tried, levels)) in made.enumerate() {
            let side = (4usize << bsl) >> plane.min(1);
            let used = (tried.rows * side).min(levels.len());
            levels.get_mut(..used).unwrap_or(&mut []).fill(0);
        }
    }

    /// Puts `choice` for the square at `r`, `c` into the superblock's samples and the
    /// grid.
    pub(super) fn apply(&mut self, r: usize, c: usize, bsl: u32, choice: &Choice) -> Node {
        let n = 4usize << bsl;
        let mut levels: [Vec<i32>; 3] = Default::default();
        let work = &mut *self.cell.work;
        for plane in 0..3 {
            let sub = plane.min(1);
            let (side, wide) = (n >> sub, 64 >> sub);
            let from = match choice.skipped {
                true => work.preds.get(plane),
                false => work.coded.get(plane),
            };
            let (Some(from), Some(into)) = (from, work.samples.get_mut(plane)) else {
                continue;
            };
            let first = (((r * 4) % 64) >> sub) * wide + (((c * 4) % 64) >> sub);
            let rows = into.get_mut(first..).unwrap_or(&mut []).chunks_mut(wide);
            for (line, row) in from.chunks_exact(side).take(side).zip(rows) {
                copy_line(line, row);
            }
            // The rows past those are left out: a level that isn't held is zero.
            let rows = choice.rows.get(plane).copied().unwrap_or(0);
            if let (Some(made), Some(kept)) = (
                work.levels
                    .get_mut(plane)
                    .and_then(|l| l.get_mut(..rows * side)),
                levels.get_mut(plane),
            ) {
                kept.extend_from_slice(made);
                made.fill(0);
            }
        }
        let block = Block {
            r,
            c,
            bsl,
            y_mode: choice.inter.mode,
            uv_mode: 0,
            tx_type: tx_type::DCT_DCT,
            skip: choice.skip,
            levels,
            inter: Some(choice.inter),
            second: choice.second,
        };
        self.grid.store(&block);
        Node::Block(Box::new(block))
    }
}
