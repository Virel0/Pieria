//! Quantization parameters (ITU-T H.265, 8.6.1): the prediction of a quantization group's
//! luma QP from its neighbours, `cu_qp_delta_abs`, and chroma's QPs.

use super::SliceDecoder;
use crate::cabac::ctx;
use crate::error::Corrupt;
use crate::tools::Tool;

/// `QpC` for `qPi` from 30 to 43 at 4:2:0 (table 8-10).
const CHROMA_QP: [i32; 14] = [29, 30, 31, 32, 33, 33, 34, 34, 35, 35, 36, 36, 37, 37];

/// `QpC` as a function of `qPi` at 4:2:0 (table 8-10).
pub(crate) fn chroma_qp(qpi: i32) -> i32 {
    match qpi {
        ..30 => qpi,
        30..=43 => CHROMA_QP.get((qpi - 30) as usize).copied().unwrap_or(37),
        _ => qpi - 6,
    }
}

impl SliceDecoder<'_> {
    /// Works out `qPY_PRED` for the quantization group starting at luma sample (`x`, `y`): the
    /// mean of the QPs to its left and above, each the last coding unit's (`qPY_PREV`) where
    /// that neighbour isn't available or lies in another coding tree block.
    pub(super) fn start_quantization_group(&mut self, x: usize, y: usize) {
        let prev = self.carried.last_qp;
        let ctb = self.lay.ctb_at(x, y);
        let at = |xn: i32, yn: i32| {
            if self.available(x, y, xn, yn) && self.lay.ctb_at(xn as usize, yn as usize) == ctb {
                i32::from(self.pic.cell(xn as usize, yn as usize).qp)
            } else {
                prev
            }
        };
        self.qp_pred = (at(x as i32 - 1, y as i32) + at(x as i32, y as i32 - 1) + 1) >> 1;
        self.update_qp();
    }

    /// Sets `QpY` from the group's prediction and `CuQpDeltaVal` (8-283).
    pub(super) fn update_qp(&mut self) {
        let off = self.p.qp_bd_offset;
        self.qp_y = (self.qp_pred + self.cu_qp_delta + 52 + 2 * off).rem_euclid(52 + off) - off;
    }

    /// `delta_qp( )` (7.3.8.14), where a transform unit sends it.
    pub(super) fn delta_qp(&mut self) -> Result<(), Corrupt> {
        if !self.pps.cu_qp_delta_enabled || self.delta_coded {
            return Ok(());
        }
        self.delta_coded = true;
        let mut abs = 0;
        while abs < 5 && self.cabac.decision(ctx::CU_QP_DELTA + usize::from(abs > 0)) {
            abs += 1;
        }
        if abs == 5 {
            // An order-0 Exp-Golomb suffix.
            let mut k = 0;
            while self.cabac.bypass() {
                abs += 1 << k;
                k += 1;
                if k > 16 {
                    return Err(Corrupt);
                }
            }
            abs += self.cabac.bypass_bits(k) as i32;
        }
        if abs != 0 {
            self.tools.hit(Tool::QpDelta);
            if self.cabac.bypass() {
                abs = -abs;
            }
        }
        let half = self.p.qp_bd_offset / 2;
        if abs < -(26 + half) || abs > 25 + half {
            return Err(Corrupt);
        }
        self.cu_qp_delta = abs;
        self.update_qp();
        Ok(())
    }

    /// The QP a transform block of component `c` is scaled with: `Qp′Y`, `Qp′Cb` or `Qp′Cr`.
    pub(super) fn scaling_qp(&self, c: usize) -> i32 {
        let off = self.p.qp_bd_offset;
        if c == 0 {
            return self.qp_y + off;
        }
        let offset = self.p.chroma_offset.get(c - 1).copied().unwrap_or(0);
        chroma_qp((self.qp_y + offset).clamp(-off, 57)) + off
    }
}
