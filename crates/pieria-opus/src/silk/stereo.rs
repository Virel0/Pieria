//! SILK's stereo: the mid-side prediction weights (RFC 6716, 4.2.7.1) and the conversion of the
//! decoded mid and side to left and right (4.2.8) (`stereo_decode_pred.c`,
//! `stereo_MS_to_LR.c`).

use super::fixed::{rshift_round, sat16, smlabb, smlawb, smulbb, smulwb};
use super::tables::{STEREO_PRED_JOINT_ICDF, STEREO_PRED_QUANT_Q13, UNIFORM3_ICDF, UNIFORM5_ICDF};
use crate::range::RangeDecoder;

/// What stereo keeps between frames (`stereo_dec_state`).
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Stereo {
    pub pred_prev_q13: [i32; 2],
    pub s_mid: [i16; 2],
    pub s_side: [i16; 2],
}

/// The two prediction weights (`silk_stereo_decode_pred`).
pub(super) fn decode_pred(rd: &mut RangeDecoder<'_>) -> [i32; 2] {
    let n = rd.icdf(&STEREO_PRED_JOINT_ICDF, 8) as i32;
    let mut ix = [[0i32; 3]; 2];
    ix[0][2] = n / 5;
    ix[1][2] = n - 5 * ix[0][2];
    for row in ix.iter_mut() {
        row[0] = rd.icdf(&UNIFORM3_ICDF, 8) as i32;
        row[1] = rd.icdf(&UNIFORM5_ICDF, 8) as i32;
    }
    let mut pred = [0i32; 2];
    for (p, row) in pred.iter_mut().zip(ix.iter()) {
        let i = (row[0] + 3 * row[2]) as usize;
        let q = |i: usize| i32::from(STEREO_PRED_QUANT_Q13.get(i).copied().unwrap_or(0));
        let low = q(i);
        let step = smulwb(q(i + 1) - low, 6554);
        *p = smlabb(low, step, 2 * row[1] + 1);
    }
    pred[0] -= pred[1];
    pred
}

impl Stereo {
    /// Turns mid `x1` and side `x2` into left and right, in place (`silk_stereo_MS_to_LR`). Each
    /// holds two samples of the frame before, then the frame of `len` samples.
    #[expect(
        clippy::indexing_slicing,
        reason = "both buffers are checked to hold the frame and its two samples before"
    )]
    pub(super) fn unmix(
        &mut self,
        x1: &mut [i16],
        x2: &mut [i16],
        pred: [i32; 2],
        fs_khz: i32,
        len: usize,
    ) {
        if x1.len() < len + 2 || x2.len() < len + 2 {
            return;
        }
        x1[..2].copy_from_slice(&self.s_mid);
        x2[..2].copy_from_slice(&self.s_side);
        self.s_mid.copy_from_slice(&x1[len..len + 2]);
        self.s_side.copy_from_slice(&x2[len..len + 2]);
        let mut p0 = self.pred_prev_q13[0];
        let mut p1 = self.pred_prev_q13[1];
        let interp = (8 * fs_khz) as usize;
        let denom = (1 << 16) / (8 * fs_khz);
        let d0 = rshift_round(smulbb(pred[0] - p0, denom), 16);
        let d1 = rshift_round(smulbb(pred[1] - p1, denom), 16);
        for n in 0..len {
            if n < interp {
                p0 += d0;
                p1 += d1;
            } else if n == interp {
                (p0, p1) = (pred[0], pred[1]);
            }
            let (a, b, c) = (i32::from(x1[n]), i32::from(x1[n + 1]), i32::from(x1[n + 2]));
            let mut sum = (a + c + (b << 1)) << 9;
            sum = smlawb(i32::from(x2[n + 1]) << 8, sum, p0);
            sum = smlawb(sum, b << 11, p1);
            x2[n + 1] = sat16(rshift_round(sum, 8));
        }
        self.pred_prev_q13 = pred;
        for n in 0..len {
            let (m, s) = (i32::from(x1[n + 1]), i32::from(x2[n + 1]));
            x1[n + 1] = sat16(m + s);
            x2[n + 1] = sat16(m - s);
        }
    }
}
