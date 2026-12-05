//! A SILK frame's side information and excitation pulses (RFC 6716, 4.2.7.1 to 4.2.7.8): its
//! type, gains, line spectral frequency indices, pitch and long-term prediction indices and
//! seed, then the pulses by the shell coder with their sign.

use super::tables::{
    DELTA_GAIN_ICDF, GAIN_ICDF, LSB_ICDF, LTP_GAIN_ICDF_0, LTP_GAIN_ICDF_1, LTP_GAIN_ICDF_2,
    LTP_PER_INDEX_ICDF, LTP_SCALE_ICDF, NLSF_EXT_ICDF, NLSF_INTERPOLATION_FACTOR_ICDF,
    PITCH_DELTA_ICDF, PITCH_LAG_ICDF, PULSES_PER_BLOCK_ICDF, RATE_LEVELS_ICDF,
    SHELL_CODE_TABLE_OFFSETS, SHELL_CODE_TABLE0, SHELL_CODE_TABLE1, SHELL_CODE_TABLE2,
    SHELL_CODE_TABLE3, SIGN_ICDF, TYPE_OFFSET_NO_VAD_ICDF, TYPE_OFFSET_VAD_ICDF, UNIFORM4_ICDF,
    UNIFORM8_ICDF,
};
use super::{Channel, Coding, MAX_FRAME, VOICED};
use crate::range::RangeDecoder;

/// The largest NLSF residual index before the extension codes.
const NLSF_QUANT_MAX_AMPLITUDE: i32 = 4;
/// Samples per shell coder block.
const SHELL: usize = 16;

/// What a frame's side information says (`SideInfoIndices`).
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Indices {
    pub signal_type: i32,
    pub quant_offset_type: i32,
    pub gains: [i32; 4],
    pub nlsf: [i32; 17],
    pub nlsf_interp_q2: i32,
    pub lag_index: i32,
    pub contour_index: i32,
    pub per_index: i32,
    pub ltp_index: [i32; 4],
    pub ltp_scale_index: i32,
    pub seed: i32,
}

impl Channel {
    /// Decodes frame `index`'s side information (`silk_decode_indices`); `lbrr` for a low
    /// bit-rate redundancy frame.
    pub(super) fn decode_indices(
        &mut self,
        rd: &mut RangeDecoder<'_>,
        index: usize,
        lbrr: bool,
        coding: Coding,
    ) {
        let mut ix = &mut self.indices;
        let vad = self.vad_flags.get(index).copied().unwrap_or(false);
        let kind = if lbrr || vad {
            rd.icdf(&TYPE_OFFSET_VAD_ICDF, 8) as i32 + 2
        } else {
            rd.icdf(&TYPE_OFFSET_NO_VAD_ICDF, 8) as i32
        };
        ix.signal_type = kind >> 1;
        ix.quant_offset_type = kind & 1;
        ix.gains[0] = if coding == Coding::Conditionally {
            rd.icdf(&DELTA_GAIN_ICDF, 8) as i32
        } else {
            let row = GAIN_ICDF
                .get(ix.signal_type as usize * 8..)
                .unwrap_or_default();
            ((rd.icdf(row, 8) as i32) << 3) + rd.icdf(&UNIFORM8_ICDF, 8) as i32
        };
        for g in ix.gains.iter_mut().take(self.nb_subfr).skip(1) {
            *g = rd.icdf(&DELTA_GAIN_ICDF, 8) as i32;
        }
        let cb = self.codebook;
        let first = cb
            .cb1_icdf
            .get((ix.signal_type >> 1) as usize * cb.vectors..)
            .unwrap_or_default();
        ix.nlsf[0] = rd.icdf(first, 8) as i32;
        let (ec_ix, _) = cb.unpack(ix.nlsf[0] as usize);
        for (i, &e) in ec_ix.iter().enumerate().take(cb.order) {
            let row = cb.ec_icdf.get(e as usize..).unwrap_or_default();
            let mut v = rd.icdf(row, 8) as i32;
            if v == 0 {
                v -= rd.icdf(&NLSF_EXT_ICDF, 8) as i32;
            } else if v == 2 * NLSF_QUANT_MAX_AMPLITUDE {
                v += rd.icdf(&NLSF_EXT_ICDF, 8) as i32;
            }
            if let Some(n) = ix.nlsf.get_mut(i + 1) {
                *n = v - NLSF_QUANT_MAX_AMPLITUDE;
            }
        }
        ix.nlsf_interp_q2 = if self.nb_subfr == 4 {
            rd.icdf(&NLSF_INTERPOLATION_FACTOR_ICDF, 8) as i32
        } else {
            4
        };
        if ix.signal_type == VOICED {
            ix = &mut self.indices;
            let mut absolute = true;
            if coding == Coding::Conditionally && self.ec_prev_signal_type == VOICED {
                let delta = rd.icdf(&PITCH_DELTA_ICDF, 8) as i32;
                if delta > 0 {
                    ix.lag_index = self.ec_prev_lag_index + delta - 9;
                    absolute = false;
                }
            }
            if absolute {
                ix.lag_index = rd.icdf(&PITCH_LAG_ICDF, 8) as i32 * (self.fs_khz >> 1);
                ix.lag_index += rd.icdf(self.lag_low_bits_icdf, 8) as i32;
            }
            self.ec_prev_lag_index = ix.lag_index;
            ix.contour_index = rd.icdf(self.contour_icdf, 8) as i32;
            ix.per_index = rd.icdf(&LTP_PER_INDEX_ICDF, 8) as i32;
            let gains: &[u8] = match ix.per_index {
                0 => &LTP_GAIN_ICDF_0,
                1 => &LTP_GAIN_ICDF_1,
                _ => &LTP_GAIN_ICDF_2,
            };
            for l in ix.ltp_index.iter_mut().take(self.nb_subfr) {
                *l = rd.icdf(gains, 8) as i32;
            }
            ix.ltp_scale_index = if coding == Coding::Independently {
                rd.icdf(&LTP_SCALE_ICDF, 8) as i32
            } else {
                0
            };
        }
        self.ec_prev_signal_type = self.indices.signal_type;
        self.indices.seed = rd.icdf(&UNIFORM4_ICDF, 8) as i32;
    }
}

/// Splits `p` pulses in two by `table` (`decode_split`).
fn split(rd: &mut RangeDecoder<'_>, p: i32, table: &[u8]) -> (i32, i32) {
    if p <= 0 {
        return (0, 0);
    }
    let at = usize::from(
        SHELL_CODE_TABLE_OFFSETS
            .get(p as usize)
            .copied()
            .unwrap_or(0),
    );
    let left = rd.icdf(table.get(at..).unwrap_or_default(), 8) as i32;
    (left, p - left)
}

/// Spreads `total` pulses over 16 samples by halving, depth first (`silk_shell_decoder`).
fn shell(rd: &mut RangeDecoder<'_>, out: &mut [i32], total: i32) {
    let (a, b) = split(rd, total, &SHELL_CODE_TABLE3);
    for (eight, half) in [a, b].into_iter().zip(out.chunks_mut(8)) {
        let (p0, p1) = split(rd, eight, &SHELL_CODE_TABLE2);
        for (four, quarter) in [p0, p1].into_iter().zip(half.chunks_mut(4)) {
            let (r0, r1) = split(rd, four, &SHELL_CODE_TABLE1);
            for (two, pair) in [r0, r1].into_iter().zip(quarter.chunks_mut(2)) {
                let (t0, t1) = split(rd, two, &SHELL_CODE_TABLE0);
                if let [x, y] = pair {
                    (*x, *y) = (t0, t1);
                }
            }
        }
    }
}

/// Decodes a frame's excitation pulses into `pulses` (`silk_decode_pulses`), with their signs.
pub(super) fn decode_pulses(
    rd: &mut RangeDecoder<'_>,
    pulses: &mut [i32; MAX_FRAME],
    signal_type: i32,
    quant_offset_type: i32,
    frame_length: usize,
) {
    let rate_row = RATE_LEVELS_ICDF
        .get((signal_type >> 1) as usize * 9..)
        .unwrap_or_default();
    let rate_level = rd.icdf(rate_row, 8);
    let blocks = frame_length.div_ceil(SHELL);
    let mut sums = [0i32; MAX_FRAME / SHELL];
    let mut shifts = [0u32; MAX_FRAME / SHELL];
    let row = |level: usize| PULSES_PER_BLOCK_ICDF.get(level * 18..).unwrap_or_default();
    for (sum, shift) in sums.iter_mut().zip(shifts.iter_mut()).take(blocks) {
        *sum = rd.icdf(row(rate_level), 8) as i32;
        while *sum == 17 {
            *shift += 1;
            // After ten extra bits the distribution leaves out the escape.
            let skip = usize::from(*shift == 10);
            *sum = rd.icdf(row(9).get(skip..).unwrap_or_default(), 8) as i32;
        }
    }
    for (block, &sum) in pulses.chunks_mut(SHELL).zip(sums.iter()).take(blocks) {
        if sum > 0 {
            shell(rd, block, sum);
        } else {
            block.fill(0);
        }
    }
    for ((block, sum), &shift) in pulses
        .chunks_mut(SHELL)
        .zip(sums.iter_mut())
        .zip(&shifts)
        .take(blocks)
    {
        if shift > 0 {
            for q in block.iter_mut() {
                let mut v = *q;
                for _ in 0..shift {
                    v = (v << 1) + rd.icdf(&LSB_ICDF, 8) as i32;
                }
                *q = v;
            }
            *sum |= (shift << 5) as i32;
        }
    }
    let base = 7 * (quant_offset_type + (signal_type << 1)) as usize;
    let signs = SIGN_ICDF.get(base..).unwrap_or_default();
    let sign_blocks = (frame_length + SHELL / 2) / SHELL;
    for (block, &p) in pulses.chunks_mut(SHELL).zip(sums.iter()).take(sign_blocks) {
        if p > 0 {
            let icdf = [
                signs.get((p & 0x1f).min(6) as usize).copied().unwrap_or(0),
                0,
            ];
            for q in block.iter_mut().filter(|q| **q > 0) {
                *q *= 2 * rd.icdf(&icdf, 8) as i32 - 1;
            }
        }
    }
}
