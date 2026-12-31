//! Decoding an intra block (clause 8.1.3, and 8.3.6.1 for P and B pictures): the DC
//! differential and its predictor, the AC coefficients and their prediction from the block
//! above or to the left, inverse quantization and the inverse transform.

use crate::block::{Damaged, coefficients, dc_differential};
use crate::pic::Pic;
use crate::state::{Pred, Quant};
use crate::tables::scan;
use crate::transform::{Block, inverse_8x8};

/// Table 74: `DQScale`, 2¹⁸ over each index; index 0 isn't used.
const DQ_SCALE: [i32; 64] = [
    0, 262_144, 131_072, 87_381, 65_536, 52_429, 43_691, 37_449, 32_768, 29_127, 26_214, 23_831,
    21_845, 20_165, 18_725, 17_476, 16_384, 15_420, 14_564, 13_797, 13_107, 12_483, 11_916, 11_398,
    10_923, 10_486, 10_082, 9_709, 9_362, 9_039, 8_738, 8_456, 8_192, 7_944, 7_710, 7_490, 7_282,
    7_085, 6_899, 6_722, 6_554, 6_394, 6_242, 6_096, 5_958, 5_825, 5_699, 5_578, 5_461, 5_350,
    5_243, 5_140, 5_041, 4_946, 4_855, 4_766, 4_681, 4_599, 4_520, 4_443, 4_369, 4_297, 4_228,
    4_161,
];

/// How a picture's intra blocks predict and scan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rule {
    /// Simple and Main profile I and BI pictures: a missing neighbour's DC is a default
    /// (figure 39); the scan follows the prediction direction.
    SimpleMainIntra,
    /// Advanced profile I and BI pictures: figure 40; the scan follows the direction.
    AdvancedIntra,
    /// Intra blocks of P and B pictures: figure 40, and one scan, `scan`.
    Inter(&'static [u8; 64]),
    /// Intra blocks of interlaced frame pictures (clause 10.5.2): figure 40; the scan follows
    /// the direction where a block predicts, and is table 242 otherwise.
    InterlacedFrame,
}

/// Scales `value`, coded with a step of `from`, to a step of `to` (clause 8.1.3.9).
#[inline]
fn scale(value: i16, from: i32, to: i32) -> i32 {
    let factor = DQ_SCALE.get(to.clamp(0, 63) as usize).copied().unwrap_or(0);
    ((i64::from(value) * i64::from(from) * i64::from(factor) + 0x20000) >> 18) as i32
}

/// A neighbour's DC as the block quantized with `q` sees it.
#[inline]
fn dc_of(p: &Pred, q: Quant) -> i32 {
    if p.quant.mquant == q.mquant {
        i32::from(p.dc)
    } else {
        scale(p.dc, p.quant.dc_step(), q.dc_step())
    }
}

/// A neighbour's AC coefficients likewise.
#[inline]
fn ac_of(values: &[i16; 7], p: &Pred, q: Quant) -> [i32; 7] {
    if p.quant == q {
        values.map(i32::from)
    } else {
        let (from, to) = (i32::from(p.quant.double) - 1, i32::from(q.double) - 1);
        values.map(|v| scale(v, from, to))
    }
}

impl Pic<'_> {
    /// The neighbours of the block at (`bx`, `by`) of a predictor grid `w` wide: above, above
    /// to the left, and to the left; None where there is no intra block of this slice.
    #[inline]
    fn neighbours(&self, blk: usize, w: usize, bx: usize, by: usize) -> [Option<Pred>; 3] {
        let grid = self.st.preds(blk);
        let top = if blk < 4 {
            self.slice_top * 2
        } else {
            self.slice_top
        };
        let get = |x: Option<usize>, y: Option<usize>| -> Option<Pred> {
            let (x, y) = (x?, y?);
            if y < top || x >= w {
                return None;
            }
            grid.get(y * w + x).copied().filter(|p| p.intra)
        };
        let (up, left) = (by.checked_sub(1), bx.checked_sub(1));
        [get(Some(bx), up), get(left, up), get(left, Some(by))]
    }

    /// An intra block's DC predictor from its neighbours above, above to the left and to the
    /// left, and its direction: left (false) or top (true) (figures 39 and 40).
    fn dc_predictor(&self, rule: Rule, [a, b, c]: [Option<Pred>; 3], q: Quant) -> (i32, bool) {
        match (rule, a, c) {
            (Rule::SimpleMainIntra, ..) => {
                let default = if self.overlap {
                    0
                } else {
                    (1024 + (q.dc_step() >> 1)) / q.dc_step().max(1)
                };
                let dc = |p: Option<Pred>| p.map_or(default, |p| dc_of(&p, q));
                let (a, b, c) = (dc(a), dc(b), dc(c));
                if (b - a).abs() <= (b - c).abs() {
                    (c, false)
                } else {
                    (a, true)
                }
            }
            (_, Some(pa), Some(pc)) => {
                let (da, dc) = (dc_of(&pa, q), dc_of(&pc, q));
                let db = b.map_or(0, |p| dc_of(&p, q));
                if (db - da).abs() <= (db - dc).abs() {
                    (dc, false)
                } else {
                    (da, true)
                }
            }
            (_, Some(pa), None) => (dc_of(&pa, q), true),
            (_, None, Some(pc)) => (dc_of(&pc, q), false),
            (_, None, None) => (0, false),
        }
    }

    /// Decodes intra block `blk` (0 to 3 luma, 4 Cb, 5 Cr) of the macroblock at (`mbx`,
    /// `mby`), quantized with `q`: its samples before the 128 is added. `ac_coded` says whether
    /// AC coefficients follow the DC, `ac_pred` whether they are predicted.
    pub(crate) fn intra_block(
        &mut self,
        (mbx, mby): (usize, usize),
        blk: usize,
        q: Quant,
        ac_coded: bool,
        ac_pred: bool,
        rule: Rule,
    ) -> Result<Block, Damaged> {
        let luma = blk < 4;
        let h = self.h;
        let dc_table = self
            .t
            .dc
            .get(usize::from(h.transdctab) * 2 + usize::from(!luma));
        let diff = dc_differential(&mut self.bits, dc_table.ok_or(Damaged)?, q.mquant)?;
        let (w, bx, by) = self.st.pred_place(mbx, mby, blk);
        let [a, b, c] = self.neighbours(blk, w, bx, by);
        let (predictor, from_top) = self.dc_predictor(rule, [a, b, c], q);
        let dc = predictor + diff;
        let mut block = [0i16; 64];
        if ac_coded {
            let set = if luma {
                let index = if self.intra_picture() {
                    h.transacfrm2
                } else {
                    h.transacfrm
                };
                self.t.coding_set(true, index, h.pqindex)
            } else {
                self.t.coding_set(false, h.transacfrm, h.pqindex)
            };
            let predicts = a.is_some() || c.is_some();
            let order: &[u8; 64] = match (rule, ac_pred, from_top) {
                (Rule::Inter(order), ..) => order,
                (Rule::InterlacedFrame, false, _) => &scan::INTERLACE_8X8,
                (Rule::InterlacedFrame, true, _) if !predicts => &scan::INTERLACE_8X8,
                (_, false, _) => &scan::INTRA_NORMAL,
                (_, true, true) => &scan::INTRA_HORIZONTAL,
                (_, true, false) => &scan::INTRA_VERTICAL,
            };
            coefficients(&mut self.bits, set, &mut self.esc, 1, 64, |i, level| {
                let at = order.get(i).copied().map_or(0, usize::from);
                if let Some(v) = block.get_mut(at) {
                    *v = level as i16;
                }
            })?;
        }
        if ac_pred {
            // The neighbour in the direction, if there is one.
            match (from_top, a, c) {
                (true, Some(p), _) => {
                    let add = ac_of(&p.top, &p, q);
                    for (v, a) in block.iter_mut().skip(1).zip(add) {
                        *v = (i32::from(*v) + a) as i16;
                    }
                }
                (false, _, Some(p)) => {
                    let add = ac_of(&p.left, &p, q);
                    for (v, a) in block.iter_mut().skip(8).step_by(8).zip(add) {
                        *v = (i32::from(*v) + a) as i16;
                    }
                }
                _ => {}
            }
        }
        let mut pred = Pred {
            dc: dc.clamp(-32768, 32767) as i16,
            quant: q,
            intra: true,
            ..Pred::default()
        };
        for (p, v) in pred.top.iter_mut().zip(block.iter().skip(1)) {
            *p = *v;
        }
        for (p, v) in pred.left.iter_mut().zip(block.iter().skip(8).step_by(8)) {
            *p = *v;
        }
        if let Some(p) = self.st.preds_mut(blk).get_mut(by * w + bx) {
            *p = pred;
        }
        let (double, add) = (
            i32::from(q.double),
            if self.h.uniform {
                0
            } else {
                i32::from(q.mquant)
            },
        );
        for v in block.iter_mut().skip(1).filter(|v| **v != 0) {
            let level = i32::from(*v);
            *v = (level * double + level.signum() * add) as i16;
        }
        block[0] = (dc * q.dc_step()) as i16;
        inverse_8x8(&mut block);
        Ok(block)
    }
}
