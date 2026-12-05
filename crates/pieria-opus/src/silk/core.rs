//! SILK's synthesis (RFC 6716, 4.2.7.9): the excitation from the pulses, then long-term and
//! short-term prediction, subframe by subframe (`decode_core.c`).

use super::fixed::{
    div32_var_q, inverse32_var_q, rand, rshift_round, sat16, smlabb, smlawb, smulwb, smulww,
};
use super::nlsf::MAX_ORDER;
use super::params::{Control, LTP_ORDER};
use super::tables::QUANTIZATION_OFFSETS_Q10;
use super::{Channel, MAX_FRAME, VOICED};

/// The residual of `input` through the prediction filter `b` of order `d`, from sample `d` on
/// (`silk_LPC_analysis_filter`); the first `d` outputs are zero.
fn analysis_filter(out: &mut [i16], input: &[i16], b: &[i16], d: usize) {
    for (ix, o) in out.iter_mut().enumerate() {
        if ix < d {
            *o = 0;
            continue;
        }
        let mut acc = 0i32;
        for (j, &c) in b.iter().enumerate().take(d) {
            acc = smlabb(
                acc,
                i32::from(input.get(ix - 1 - j).copied().unwrap_or(0)),
                i32::from(c),
            );
        }
        let x = i32::from(input.get(ix).copied().unwrap_or(0)) << 12;
        *o = sat16(rshift_round(x.wrapping_sub(acc), 12));
    }
}

impl Channel {
    /// Synthesizes the frame into `xq` from its `pulses` and parameters (`silk_decode_core`).
    #[expect(
        clippy::indexing_slicing,
        clippy::too_many_lines,
        reason = "the reference's buffer arithmetic: lags are clamped to 18 ms and every buffer \
                  is sized for the longest frame, so no index goes past one"
    )]
    pub(super) fn decode_core(
        &mut self,
        ctrl: &mut Control,
        xq: &mut [i16],
        pulses: &[i32; MAX_FRAME],
    ) {
        let ix = self.indices;
        let offset_q10 = i32::from(
            QUANTIZATION_OFFSETS_Q10
                .get(((ix.signal_type >> 1) * 2 + ix.quant_offset_type) as usize)
                .copied()
                .unwrap_or(0),
        );
        let interpolated = ix.nlsf_interp_q2 < 4;
        let mut exc = [0i32; MAX_FRAME];
        let mut seed = ix.seed;
        for (e, &p) in exc.iter_mut().zip(pulses).take(self.frame_length) {
            seed = rand(seed);
            let mut v = p << 14;
            if v > 0 {
                v -= 80 << 4;
            } else if v < 0 {
                v += 80 << 4;
            }
            v += offset_q10 << 4;
            if seed < 0 {
                v = -v;
            }
            *e = v;
            seed = seed.wrapping_add(p);
        }
        let mut s_lpc = [0i32; MAX_FRAME / 4 + MAX_ORDER];
        s_lpc[..MAX_ORDER].copy_from_slice(&self.s_lpc_q14);
        let mut s_ltp = [0i16; MAX_FRAME];
        let mut s_ltp_q15 = [0i32; 2 * MAX_FRAME];
        let mut ltp_idx = self.ltp_mem_length;
        let sub = self.subfr_length;
        let order = self.lpc_order;
        let mut lag = 0;
        for k in 0..self.nb_subfr {
            let a = ctrl.lpc_q12[k >> 1];
            let gain = ctrl.gains_q16[k];
            let gain_q10 = gain >> 6;
            let mut inv_gain = inverse32_var_q(gain, 47);
            let gain_adj = if gain != self.prev_gain_q16 {
                let adj = div32_var_q(self.prev_gain_q16, gain, 16);
                for s in s_lpc.iter_mut().take(MAX_ORDER) {
                    *s = smulww(adj, *s);
                }
                adj
            } else {
                1 << 16
            };
            self.prev_gain_q16 = gain;
            let mut signal_type = ix.signal_type;
            let mut b = [0i16; LTP_ORDER];
            b.copy_from_slice(&ctrl.ltp_q14[k * LTP_ORDER..(k + 1) * LTP_ORDER]);
            if self.loss_count > 0
                && self.prev_signal_type == VOICED
                && ix.signal_type != VOICED
                && k < 2
            {
                b = [0, 0, 4096, 0, 0];
                signal_type = VOICED;
                ctrl.pitch[k] = self.lag_prev;
            }
            if signal_type == VOICED {
                lag = ctrl.pitch[k] as usize;
                if k == 0 || (k == 2 && interpolated) {
                    // Lags are at most 18 ms, inside the 20 ms the buffer keeps.
                    let Some(start) = self.ltp_mem_length.checked_sub(lag + order + LTP_ORDER / 2)
                    else {
                        continue;
                    };
                    if k == 2 {
                        let n = 2 * sub;
                        self.out_buf[self.ltp_mem_length..self.ltp_mem_length + n]
                            .copy_from_slice(&xq[..n]);
                    }
                    let len = self.ltp_mem_length - start;
                    analysis_filter(
                        &mut s_ltp[start..start + len],
                        &self.out_buf[start + k * sub..start + k * sub + len],
                        &a,
                        order,
                    );
                    if k == 0 {
                        inv_gain = smulwb(inv_gain, ctrl.ltp_scale_q14) << 2;
                    }
                    for i in 0..lag + LTP_ORDER / 2 {
                        s_ltp_q15[ltp_idx - i - 1] =
                            smulwb(inv_gain, i32::from(s_ltp[self.ltp_mem_length - i - 1]));
                    }
                } else if gain_adj != 1 << 16 {
                    for i in 0..lag + LTP_ORDER / 2 {
                        s_ltp_q15[ltp_idx - i - 1] = smulww(gain_adj, s_ltp_q15[ltp_idx - i - 1]);
                    }
                }
            }
            let exc_sub = &exc[k * sub..(k + 1) * sub];
            let mut res = [0i32; MAX_FRAME / 4];
            if signal_type == VOICED {
                for (i, r) in res.iter_mut().enumerate().take(sub) {
                    let p = ltp_idx - lag + LTP_ORDER / 2;
                    let mut pred = 2i32;
                    for (j, &bj) in b.iter().enumerate() {
                        pred = smlawb(pred, s_ltp_q15[p - j], i32::from(bj));
                    }
                    *r = exc_sub[i].wrapping_add(pred << 1);
                    s_ltp_q15[ltp_idx] = r.wrapping_shl(1);
                    ltp_idx += 1;
                }
            } else {
                res[..sub].copy_from_slice(exc_sub);
            }
            for i in 0..sub {
                let mut pred = (order >> 1) as i32;
                for (j, &aj) in a.iter().enumerate().take(order) {
                    pred = smlawb(pred, s_lpc[MAX_ORDER + i - j - 1], i32::from(aj));
                }
                s_lpc[MAX_ORDER + i] = res[i].wrapping_add(pred.wrapping_shl(4));
                xq[k * sub + i] = sat16(rshift_round(smulww(s_lpc[MAX_ORDER + i], gain_q10), 8));
            }
            s_lpc.copy_within(sub..sub + MAX_ORDER, 0);
        }
        self.s_lpc_q14.copy_from_slice(&s_lpc[..MAX_ORDER]);
    }
}
