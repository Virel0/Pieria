//! SILK's resampler from its internal rate (8, 12 or 16 kHz) up to 48 kHz (RFC 6716, 4.2.9, as
//! the reference decoder does it, with RFC 8251's buffer fix): a delay line, then a 2x
//! all-pass upsampler and a 12-phase interpolating filter (`resampler.c`,
//! `resampler_private_IIR_FIR.c`, `resampler_private_up2_HQ.c`).

use super::fixed::{rshift_round, sat16, smlabb, smlawb, smulbb, smulwb, smulww};
use super::tables::{FRAC_FIR_12, UP2_HQ};

/// The interpolating filter's length.
const FIR_ORDER: usize = 8;
/// The most input samples a batch takes: 10 ms at 16 kHz.
const MAX_BATCH: usize = 160;

/// One channel's resampler state (`silk_resampler_state_struct`).
#[derive(Debug, Clone, Copy)]
pub(super) struct Resampler {
    s_iir: [i32; 6],
    s_fir: [i16; FIR_ORDER],
    delay_buf: [i16; 48],
    fs_in_khz: usize,
    input_delay: usize,
    batch: usize,
    inv_ratio_q16: i32,
}

impl Resampler {
    /// A resampler from `fs_khz` (8, 12 or 16) to 48 kHz (`silk_resampler_init`).
    pub(super) fn new(fs_khz: usize) -> Self {
        let input_delay = match fs_khz {
            12 => 4,
            16 => 7,
            _ => 0,
        };
        let fs_in = fs_khz as i32 * 1000;
        // Interpolating from the 2x upsampled input: in * 2^15 / 48000, scaled to Q16.
        let mut inv = ((fs_in << 15) / 48000) << 2;
        while smulww(inv, 48000) < fs_in << 1 {
            inv += 1;
        }
        Self {
            s_iir: [0; 6],
            s_fir: [0; FIR_ORDER],
            delay_buf: [0; 48],
            fs_in_khz: fs_khz,
            input_delay,
            batch: fs_khz * 10,
            inv_ratio_q16: inv,
        }
    }

    /// Resamples `input` into `out`, which takes six, four or three times as many samples
    /// (`silk_resampler`).
    pub(super) fn run(&mut self, out: &mut [i16], input: &[i16]) {
        let fs = self.fs_in_khz;
        let n = fs - self.input_delay;
        let len = input.len();
        if len < fs {
            return;
        }
        if let (Some(d), Some(s)) = (self.delay_buf.get_mut(self.input_delay..fs), input.get(..n)) {
            d.copy_from_slice(s);
        }
        let head = self.delay_buf;
        let (first, rest) = out.split_at_mut(48.min(out.len()));
        self.iir_fir(first, head.get(..fs).unwrap_or_default());
        self.iir_fir(
            rest,
            input.get(n..len - self.input_delay).unwrap_or_default(),
        );
        if let (Some(d), Some(s)) = (
            self.delay_buf.get_mut(..self.input_delay),
            input.get(len - self.input_delay..),
        ) {
            d.copy_from_slice(s);
        }
    }

    /// Upsamples by 2 then interpolates, a batch at a time (`silk_resampler_private_IIR_FIR`).
    #[expect(
        clippy::indexing_slicing,
        reason = "batches are at most `MAX_BATCH` samples, which `buf` holds twice over"
    )]
    fn iir_fir(&mut self, mut out: &mut [i16], mut input: &[i16]) {
        let mut buf = [0i16; 2 * MAX_BATCH + FIR_ORDER];
        buf[..FIR_ORDER].copy_from_slice(&self.s_fir);
        loop {
            let n = input.len().min(self.batch);
            up2_hq(
                &mut self.s_iir,
                &mut buf[FIR_ORDER..FIR_ORDER + 2 * n],
                &input[..n],
            );
            let max_index = (n as i32) << 17;
            let written = interpolate(out, &buf, max_index, self.inv_ratio_q16);
            let skip = written.min(out.len());
            out = &mut out[skip..];
            input = &input[n..];
            if input.is_empty() {
                self.s_fir.copy_from_slice(&buf[2 * n..2 * n + FIR_ORDER]);
                break;
            }
            buf.copy_within(2 * n..2 * n + FIR_ORDER, 0);
        }
    }
}

/// The 2x upsampler: two chains of three all-pass sections, one for even outputs and one for
/// odd (`silk_resampler_private_up2_HQ`).
fn up2_hq(s: &mut [i32; 6], out: &mut [i16], input: &[i16]) {
    let (even, odd) = s.split_at_mut(3);
    for ([a, b], &x) in out.as_chunks_mut::<2>().0.iter_mut().zip(input) {
        let x = i32::from(x) << 10;
        *a = allpass3(even, &UP2_HQ[0], x);
        *b = allpass3(odd, &UP2_HQ[1], x);
    }
}

/// Three all-pass sections in a row, with their states `st`.
fn allpass3(st: &mut [i32], coef: &[i16; 3], x: i32) -> i16 {
    let [s0, s1, s2] = st else {
        return 0;
    };
    let y = x.wrapping_sub(*s0);
    let t = smulwb(y, i32::from(coef[0]));
    let o1 = s0.wrapping_add(t);
    *s0 = x.wrapping_add(t);
    let y = o1.wrapping_sub(*s1);
    let t = smulwb(y, i32::from(coef[1]));
    let o2 = s1.wrapping_add(t);
    *s1 = o1.wrapping_add(t);
    let y = o2.wrapping_sub(*s2);
    let t = smlawb(y, y, i32::from(coef[2]));
    let o3 = s2.wrapping_add(t);
    *s2 = o2.wrapping_add(t);
    sat16(rshift_round(o3, 10))
}

/// Interpolates `buf` at steps of `step` (Q16) up to `max_index`, into `out`; gives how many
/// samples it wrote (`silk_resampler_private_IIR_FIR_INTERPOL`).
fn interpolate(out: &mut [i16], buf: &[i16], max_index: i32, step: i32) -> usize {
    let mut index = 0;
    let mut written = 0;
    while index < max_index {
        let phase = smulwb(index & 0xffff, 12) as usize;
        let at = (index >> 16) as usize;
        let (Some(taps), Some(mirror), Some(x)) = (
            FRAC_FIR_12.get(phase),
            FRAC_FIR_12.get(11 - phase.min(11)),
            buf.get(at..at + 8)
                .and_then(|x| <&[i16; 8]>::try_from(x).ok()),
        ) else {
            break;
        };
        let [x0, x1, x2, x3, x4, x5, x6, x7] = x.map(i32::from);
        let mut r = smulbb(x0, i32::from(taps[0]));
        r = smlabb(r, x1, i32::from(taps[1]));
        r = smlabb(r, x2, i32::from(taps[2]));
        r = smlabb(r, x3, i32::from(taps[3]));
        r = smlabb(r, x4, i32::from(mirror[3]));
        r = smlabb(r, x5, i32::from(mirror[2]));
        r = smlabb(r, x6, i32::from(mirror[1]));
        r = smlabb(r, x7, i32::from(mirror[0]));
        if let Some(o) = out.get_mut(written) {
            *o = sat16(rshift_round(r, 15));
        }
        written += 1;
        index += step;
    }
    written
}
