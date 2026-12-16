//! The core at twice its rate in fixed point, as ffmpeg's decoder gives it under lossless (XLL)
//! audio at 96 kHz: the core's 32 subbands in the lower half of X96's 64-band filter bank (6.2.3),
//! the upper half silent, X96's own residual left out. The arithmetic was measured from ffmpeg's
//! output as a black box (`docs/observations/dts-fixed-core.md`): the 32-band bank's split
//! carried one size up, the outer scales 0.25 / (√2 × 2cos((2k + 1)π/256)) and
//! −0.25 / (√2 × 2sin((2k + 1)π/256)), and D.9's window times 2^29, rounded, the sums over 2^20.

use super::{at, coefficient, dct3_16, dct4_16, mul, set, set32};
use crate::filter64::coefficients::PROTOTYPE;

/// Subbands of the 64-band bank, and samples per slot.
pub(crate) const BANDS: usize = 64;
/// Half of them: the core's.
const HALF: usize = BANDS / 2;
/// Taps of the window.
const TAPS: usize = 1024;
/// Past this sum of a slot's subband sample magnitudes, the samples are taken over 4, rounded,
/// and the modulation's output times 4, as in the 32-band bank.
pub(crate) const THRESHOLD: i64 = 1 << 22;

/// `v` rounded to 24 significant bits, as (value, fractional bits): over 2^23 below 1, one bit
/// fewer for each doubling past it, as the 32-band bank's scales are
/// (`docs/observations/dts-fixed-core.md`).
fn q24(v: f64) -> (i32, u32) {
    let mut bits = 23u32;
    while bits > 0 && v.abs() >= f64::from(1u32 << (23 - bits)) {
        bits -= 1;
    }
    ((v * f64::from(1u32 << bits)).round() as i32, bits)
}

/// The 64-band bank's constants: the 32-point DCT-IV split's scales 1/(2cos((2k + 1)π/128)) and
/// −1/(2sin((2k + 1)π/128)), the 32-point DCT-III's Lee scales 1/(2cos((2k + 1)π/64)), the
/// outer scales, each rounded to 24 bits, and the window. Every coefficient lies at least 0.009
/// of its last bit from a rounding tie, so that computing them is as exact as a table.
#[derive(Debug, Clone)]
pub(crate) struct Constants {
    sum: [(i32, u32); 16],
    difference: [(i32, u32); 16],
    lee: [(i32, u32); 16],
    outer_sum: [(i32, u32); HALF],
    outer_difference: [(i32, u32); HALF],
    window: Box<[i32; TAPS]>,
}

impl Default for Constants {
    fn default() -> Self {
        use std::f64::consts::{FRAC_1_SQRT_2, PI};
        let angle = |k: usize, n: f64| (2 * k + 1) as f64 * PI / n;
        let mut window = Box::new([0; TAPS]);
        for (i, w) in window.iter_mut().enumerate() {
            // D.9 prints the first half; coefficient 1,023 − i is the negative of i.
            let p = match PROTOTYPE.get(i) {
                Some(&p) => p,
                None => -PROTOTYPE.get(TAPS - 1 - i).copied().unwrap_or(0.0),
            };
            *w = (p * f64::from(1u32 << 29)).round() as i32;
        }
        let outer = 0.25 * FRAC_1_SQRT_2;
        Self {
            sum: std::array::from_fn(|k| q24(1.0 / (2.0 * angle(k, 128.0).cos()))),
            difference: std::array::from_fn(|k| q24(-1.0 / (2.0 * angle(k, 128.0).sin()))),
            lee: std::array::from_fn(|k| q24(1.0 / (2.0 * angle(k, 64.0).cos()))),
            outer_sum: std::array::from_fn(|k| q24(outer / (2.0 * angle(k, 256.0).cos()))),
            outer_difference: std::array::from_fn(|k| q24(-outer / (2.0 * angle(k, 256.0).sin()))),
            window,
        }
    }
}

impl Constants {
    /// The 32-point DCT-IV of `a`, split into a 16-point DCT-IV of the pair sums and a 16-point
    /// DCT-III of the crossed sums, as the 32-band bank's 16-point one is.
    fn dct4_32(&self, a: &[i64; HALF]) -> [i64; HALF] {
        let sums: [i64; 16] = std::array::from_fn(|i| at(a, 2 * i) + at(a, 2 * i + 1));
        let crossed: [i64; 16] =
            std::array::from_fn(|i| at(a, 2 * i) + if i > 0 { at(a, 2 * i - 1) } else { 0 });
        let s = dct4_16(&sums);
        let d = dct3_16(&crossed);
        let mut out = [0; HALF];
        for k in 0..16 {
            let (x, y) = (at(&s, k), at(&d, k));
            set(&mut out, k, mul(coefficient(&self.sum, k), x + y));
            set(
                &mut out,
                HALF - 1 - k,
                mul(coefficient(&self.difference, k), x - y),
            );
        }
        out
    }

    /// The 32-point DCT-III of `b`, by Lee's split into two 16-point ones.
    fn dct3_32(&self, b: &[i64; HALF]) -> [i64; HALF] {
        let even: [i64; 16] = std::array::from_fn(|i| at(b, 2 * i));
        let odd: [i64; 16] =
            std::array::from_fn(|i| at(b, 2 * i + 1) + if i > 0 { at(b, 2 * i - 1) } else { 0 });
        let g = dct3_16(&even);
        let h = dct3_16(&odd);
        let mut out = [0; HALF];
        for k in 0..16 {
            let t = mul(coefficient(&self.lee, k), at(&h, k));
            set(&mut out, k, at(&g, k) + t);
            set(&mut out, HALF - 1 - k, at(&g, k) - t);
        }
        out
    }

    /// C.3.6's cosine modulation taken to 64 bands, of one slot's 32 core subband samples with
    /// the upper 32 silent. Where their magnitudes sum past 2^22 they are taken over 4, rounded,
    /// and the result times 4.
    pub(crate) fn modulate(&self, x: &[i32; HALF]) -> [i32; BANDS] {
        let total: i64 = x.iter().map(|&v| i64::from(v).abs()).sum();
        let shift = if total > THRESHOLD { 2 } else { 0 };
        let v = |i: usize| {
            let v = i64::from(x.get(i).copied().unwrap_or(0));
            (v + ((1 << shift) >> 1)) >> shift
        };
        let a: [i64; HALF] = std::array::from_fn(|i| v(2 * i) + v(2 * i + 1));
        let b: [i64; HALF] =
            std::array::from_fn(|i| v(2 * i) + if i > 0 { v(2 * i - 1) } else { 0 });
        let big = self.dct4_32(&a);
        let small = self.dct3_32(&b);
        let mut out = [0; BANDS];
        for k in 0..HALF {
            let (x, y) = (at(&big, k), at(&small, k));
            set32(
                &mut out,
                k,
                mul(coefficient(&self.outer_sum, k), x + y) << shift,
            );
            set32(
                &mut out,
                BANDS - 1 - k,
                mul(coefficient(&self.outer_difference, k), x - y) << shift,
            );
        }
        out
    }
}

/// One channel's fixed-point 64-band filter bank: the last 16 slots' modulated samples, and the
/// half of the window's sums the next slot takes over.
#[derive(Debug, Clone)]
pub(crate) struct Synthesis {
    history: Box<[i32; TAPS]>,
    carry: [i64; BANDS],
}

impl Default for Synthesis {
    fn default() -> Self {
        Self {
            history: Box::new([0; TAPS]),
            carry: [0; BANDS],
        }
    }
}

/// `x` over 2^20, rounded: the window's scale.
fn window_round(x: i64) -> i64 {
    (x + (1 << 19)) >> 20
}

impl Synthesis {
    /// Turns one slot's 32 core subband samples into 64 PCM samples, 24-bit, into `out`: the
    /// window sums the slot's half and the half carried from the slot before, each rounded.
    pub(crate) fn run(&mut self, c: &Constants, subbands: &[i32; HALF], out: &mut [i32]) {
        let modulated = c.modulate(subbands);
        self.history.copy_within(..TAPS - BANDS, BANDS);
        if let Some(head) = self.history.get_mut(..BANDS) {
            head.copy_from_slice(&modulated);
        }
        let x = |i: usize| i64::from(self.history.get(i).copied().unwrap_or(0));
        let w = |i: usize| i64::from(c.window.get(i).copied().unwrap_or(0));
        for (i, y) in out.iter_mut().enumerate().take(BANDS) {
            let k = BANDS - 1 - i;
            let (mut now, mut next) = (0i64, 0i64);
            for j in (0..TAPS).step_by(2 * BANDS) {
                now += w(i + j) * (x(i + j) - x(j + k));
                next += w(BANDS + i + j) * (-x(i + j) - x(j + k));
            }
            let carried = self.carry.get(i).copied().unwrap_or(0);
            *y = (window_round(now) + carried).clamp(-(1 << 23), (1 << 23) - 1) as i32;
            if let Some(c) = self.carry.get_mut(i) {
                *c = window_round(next);
            }
        }
    }
}

/// Interpolates the LFE channel at the core's rate, `lfe`, by 2 into `out`, `last` the sample
/// before it; gives the last sample. Each pair of outputs lies a quarter and three quarters of
/// the way from the sample before to the sample, as in floating point
/// (`docs/observations/dts-extensions.md`), the quarter of their difference rounded half away
/// from zero.
pub(crate) fn interpolate(mut last: i32, lfe: &[i32], out: &mut [i32]) -> i32 {
    for (&x, pair) in lfe.iter().zip(out.as_chunks_mut::<2>().0) {
        let d = x - last;
        let quarter = ((d.abs() + 2) >> 2) * d.signum();
        *pair = [last + quarter, x - quarter];
        last = x;
    }
    last
}

#[cfg(test)]
mod tests;
