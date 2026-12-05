//! A SILK frame's parameters from its indices (RFC 6716, 4.2.7.4 to 4.2.7.6): the subframe
//! gains, the prediction filters, the pitch lags and the long-term prediction filters
//! (`decode_parameters.c`, `gain_quant.c`, `decode_pitch.c`).

use super::fixed::{log2lin, smulwb};
use super::nlsf::{MAX_ORDER, bwexpand, to_lpc};
use super::tables::{
    CB_LAGS_STAGE2, CB_LAGS_STAGE2_10_MS, CB_LAGS_STAGE3, CB_LAGS_STAGE3_10_MS, LTP_GAIN_VQ_0,
    LTP_GAIN_VQ_1, LTP_GAIN_VQ_2, LTP_SCALES_Q14,
};
use super::{Channel, Coding, VOICED};

/// Long-term prediction taps.
pub(super) const LTP_ORDER: usize = 5;

/// What a frame's indices decode to (`silk_decoder_control`).
#[derive(Debug, Clone, Default)]
pub(super) struct Control {
    pub pitch: [i32; 4],
    pub gains_q16: [i32; 4],
    /// The filters of the first and second half of the frame.
    pub lpc_q12: [[i16; MAX_ORDER]; 2],
    pub ltp_q14: [i16; 4 * LTP_ORDER],
    pub ltp_scale_q14: i32,
}

/// The subframe gains from their indices (`silk_gains_dequant`), updating the last index.
fn dequant_gains(out: &mut [i32; 4], ind: &[i32; 4], prev: &mut i32, conditional: bool, n: usize) {
    const N_LEVELS: i32 = 64;
    const OFFSET: i32 = (2 * 128) / 6 + 16 * 128;
    const INV_SCALE_Q16: i32 = (65536 * (((88 - 2) * 128) / 6)) / (N_LEVELS - 1);
    for (k, (g, &i)) in out.iter_mut().zip(ind).enumerate().take(n) {
        if k == 0 && !conditional {
            *prev = i.max(*prev - 16);
        } else {
            let tmp = i - 4;
            let threshold = 2 * 36 - N_LEVELS + *prev;
            if tmp > threshold {
                *prev += (tmp << 1) - threshold;
            } else {
                *prev += tmp;
            }
        }
        *prev = (*prev).clamp(0, N_LEVELS - 1);
        *g = log2lin((smulwb(INV_SCALE_Q16, *prev) + OFFSET).min(3967));
    }
}

/// The pitch lag of each subframe (`silk_decode_pitch`).
fn decode_pitch(lag_index: i32, contour: i32, fs_khz: i32, nb_subfr: usize) -> [i32; 4] {
    let (table, size): (&[i8], usize) = match (fs_khz, nb_subfr) {
        (8, 4) => (&CB_LAGS_STAGE2, 11),
        (8, _) => (&CB_LAGS_STAGE2_10_MS, 3),
        (_, 4) => (&CB_LAGS_STAGE3, 34),
        _ => (&CB_LAGS_STAGE3_10_MS, 12),
    };
    let min_lag = 2 * fs_khz;
    let max_lag = 18 * fs_khz;
    let lag = min_lag + lag_index;
    let mut out = [0; 4];
    for (k, o) in out.iter_mut().enumerate().take(nb_subfr) {
        let offset = usize::try_from(contour).ok().map_or(0, |c| k * size + c);
        let delta = i32::from(table.get(offset).copied().unwrap_or(0));
        *o = (lag + delta).clamp(min_lag, max_lag);
    }
    out
}

impl Channel {
    /// Decodes the frame's parameters from its indices (`silk_decode_parameters`).
    pub(super) fn decode_parameters(&mut self, coding: Coding) -> Control {
        let mut ctrl = Control::default();
        let ix = self.indices;
        dequant_gains(
            &mut ctrl.gains_q16,
            &ix.gains,
            &mut self.last_gain_index,
            coding == Coding::Conditionally,
            self.nb_subfr,
        );
        let order = self.lpc_order;
        let nlsf = self.codebook.decode(&ix.nlsf);
        ctrl.lpc_q12[1] = to_lpc(&nlsf, order);
        let mut interp = ix.nlsf_interp_q2;
        if self.first_frame_after_reset {
            interp = 4;
            self.indices.nlsf_interp_q2 = 4;
        }
        if interp < 4 {
            let mut nlsf0 = [0i16; MAX_ORDER];
            for ((n0, &n), &p) in nlsf0
                .iter_mut()
                .zip(&nlsf)
                .zip(&self.prev_nlsf_q15)
                .take(order)
            {
                *n0 = (i32::from(p) + ((interp * (i32::from(n) - i32::from(p))) >> 2)) as i16;
            }
            ctrl.lpc_q12[0] = to_lpc(&nlsf0, order);
        } else {
            ctrl.lpc_q12[0] = ctrl.lpc_q12[1];
        }
        self.prev_nlsf_q15 = nlsf;
        if self.loss_count > 0 {
            for filter in ctrl.lpc_q12.iter_mut() {
                bwexpand(filter.get_mut(..order).unwrap_or_default(), 63570);
            }
        }
        if ix.signal_type == VOICED {
            ctrl.pitch = decode_pitch(ix.lag_index, ix.contour_index, self.fs_khz, self.nb_subfr);
            let codebook: &[i8] = match ix.per_index {
                0 => &LTP_GAIN_VQ_0,
                1 => &LTP_GAIN_VQ_1,
                _ => &LTP_GAIN_VQ_2,
            };
            for (taps, &index) in ctrl
                .ltp_q14
                .chunks_mut(LTP_ORDER)
                .zip(&ix.ltp_index)
                .take(self.nb_subfr)
            {
                let row = codebook
                    .get(index as usize * LTP_ORDER..)
                    .unwrap_or_default();
                for (t, &c) in taps.iter_mut().zip(row) {
                    *t = i16::from(c) << 7;
                }
            }
            ctrl.ltp_scale_q14 = i32::from(
                LTP_SCALES_Q14
                    .get(ix.ltp_scale_index as usize)
                    .copied()
                    .unwrap_or(0),
            );
        } else {
            self.indices.per_index = 0;
        }
        ctrl
    }
}
