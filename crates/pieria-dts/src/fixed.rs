//! The core decoded in fixed point, as a DTS-HD lossless (XLL) stream's residual was taken
//! against it. ETSI TS 102 114 gives the core in real numbers only; this arithmetic was measured
//! from ffmpeg's decoder run as a black box (`docs/observations/dts-fixed-core.md`): the cosine
//! modulation splits as C.3.6 does, its 16-point DCT-IV the same way again and its 16-point
//! DCT-III by Lee's split, down to 8-point transforms, every coefficient rounded to 24 bits and
//! every product rounded; the window sums the frame's and the slot before's halves each rounded;
//! the LFE channel's interpolation is a filter of its own.

use crate::header::BANDS;

mod decoder;
mod tables;
mod wide;

pub use decoder::{FixedDecoder, FixedFrame};

use tables::{DCT3, DCT4, DIFF16, DIFF32, LEE, LFE64, SUM16, SUM32, WINDOW};

/// The largest sum of a slot's subband sample magnitudes the arithmetic was measured to:
/// past it, whether ffmpeg's decoder takes them over more than 4 isn't known.
pub(crate) const LIMIT: i64 = 1 << 24;

/// `x` times a coefficient with `bits` fractional bits, rounded.
fn mul((c, bits): (i32, u32), x: i64) -> i64 {
    (i64::from(c) * x + (1 << (bits - 1))) >> bits
}

/// An 8-point transform by `matrix` (Q23), each output rounded once.
fn transform(matrix: &[[i32; 8]; 8], v: &[i64; 8]) -> [i64; 8] {
    matrix.map(|row| {
        let sum: i64 = row.iter().zip(v).map(|(&c, &x)| i64::from(c) * x).sum();
        (sum + (1 << 22)) >> 23
    })
}

/// The 16-point DCT-IV of `a`, by C.3.6's split into an 8-point DCT-IV and DCT-III.
fn dct4_16(a: &[i64; 16]) -> [i64; 16] {
    let sums: [i64; 8] = std::array::from_fn(|i| at(a, 2 * i) + at(a, 2 * i + 1));
    let crossed: [i64; 8] =
        std::array::from_fn(|i| at(a, 2 * i) + if i > 0 { at(a, 2 * i - 1) } else { 0 });
    let s = transform(&DCT4, &sums);
    let d = transform(&DCT3, &crossed);
    let mut out = [0; 16];
    for k in 0..8 {
        let (x, y) = (at(&s, k), at(&d, k));
        set(&mut out, k, mul(coefficient(&SUM16, k), x + y));
        set(&mut out, 15 - k, mul(coefficient(&DIFF16, k), x - y));
    }
    out
}

/// The 16-point DCT-III of `b`, by Lee's split into two 8-point ones.
fn dct3_16(b: &[i64; 16]) -> [i64; 16] {
    let even: [i64; 8] = std::array::from_fn(|i| at(b, 2 * i));
    let odd: [i64; 8] =
        std::array::from_fn(|i| at(b, 2 * i + 1) + if i > 0 { at(b, 2 * i - 1) } else { 0 });
    let g = transform(&DCT3, &even);
    let h = transform(&DCT3, &odd);
    let mut out = [0; 16];
    for k in 0..8 {
        let t = mul(coefficient(&LEE, k), at(&h, k));
        set(&mut out, k, at(&g, k) + t);
        set(&mut out, 15 - k, at(&g, k) - t);
    }
    out
}

/// C.3.6's cosine modulation of one slot's 32 subband samples, in fixed point. Where their
/// magnitudes sum past 2^22 they are taken over 4, rounded, and the result times 4.
pub(crate) fn modulate(x: &[i32; BANDS]) -> [i32; BANDS] {
    let total: i64 = x.iter().map(|&v| i64::from(v).abs()).sum();
    let shift = if total > 1 << 22 { 2 } else { 0 };
    let v = |i: usize| {
        let v = i64::from(x.get(i).copied().unwrap_or(0));
        (v + ((1 << shift) >> 1)) >> shift
    };
    let a: [i64; 16] = std::array::from_fn(|i| v(2 * i) + v(2 * i + 1));
    let b: [i64; 16] = std::array::from_fn(|i| v(2 * i) + if i > 0 { v(2 * i - 1) } else { 0 });
    let big = dct4_16(&a);
    let small = dct3_16(&b);
    let mut out = [0; BANDS];
    for k in 0..16 {
        let (x, y) = (at(&big, k), at(&small, k));
        set32(&mut out, k, mul(coefficient(&SUM32, k), x + y) << shift);
        set32(
            &mut out,
            31 - k,
            mul(coefficient(&DIFF32, k), x - y) << shift,
        );
    }
    out
}

/// Value `i` of `v`, 0 past its end.
fn at(v: &[i64], i: usize) -> i64 {
    v.get(i).copied().unwrap_or(0)
}

/// Sets value `i` of `v`, if it's there.
fn set(v: &mut [i64], i: usize, x: i64) {
    if let Some(slot) = v.get_mut(i) {
        *slot = x;
    }
}

/// Sets value `i` of `v` to `x`, which the modulation keeps within 32 bits.
fn set32(v: &mut [i32], i: usize, x: i64) {
    if let Some(slot) = v.get_mut(i) {
        *slot = x as i32;
    }
}

/// Coefficient `k` of `table`.
fn coefficient(table: &[(i32, u32)], k: usize) -> (i32, u32) {
    table.get(k).copied().unwrap_or((0, 1))
}

/// One channel's fixed-point synthesis filter bank: the last 16 slots' modulated samples, and
/// the half of the window's sums the next slot takes over.
#[derive(Debug, Clone)]
pub(crate) struct Synthesis {
    history: [i32; 512],
    carry: [i64; BANDS],
}

impl Default for Synthesis {
    fn default() -> Self {
        Self {
            history: [0; 512],
            carry: [0; BANDS],
        }
    }
}

/// `x` over 2^21, rounded: the window's scale.
fn window_round(x: i64) -> i64 {
    (x + (1 << 20)) >> 21
}

impl Synthesis {
    /// Turns one slot's subband samples into 32 PCM samples, 24-bit, into `out`.
    pub(crate) fn run(&mut self, subbands: &[i32; BANDS], out: &mut [i32]) {
        let modulated = modulate(subbands);
        self.history.copy_within(..480, 32);
        if let Some(head) = self.history.get_mut(..BANDS) {
            head.copy_from_slice(&modulated);
        }
        let x = |i: usize| i64::from(self.history.get(i).copied().unwrap_or(0));
        let w = |i: usize| i64::from(WINDOW.get(i).copied().unwrap_or(0));
        for (i, y) in out.iter_mut().enumerate().take(BANDS) {
            let k = BANDS - 1 - i;
            let (mut now, mut next) = (0i64, 0i64);
            for j in (0..512).step_by(64) {
                now += w(i + j) * (x(i + j) - x(j + k));
                next += w(32 + i + j) * (-x(i + j) - x(j + k));
            }
            let carried = self.carry.get(i).copied().unwrap_or(0);
            *y = (window_round(now) + carried).clamp(-(1 << 23), (1 << 23) - 1) as i32;
            if let Some(c) = self.carry.get_mut(i) {
                *c = window_round(next);
            }
        }
    }
}

/// The LFE channel's fixed-point interpolation by 64: the last eight decimated samples, newest
/// first.
#[derive(Debug, Clone, Default)]
pub(crate) struct LfeInterpolator {
    history: [i64; 8],
}

impl LfeInterpolator {
    /// Interpolates `decimated` into 64 samples each, 24-bit, into `out`.
    pub(crate) fn run(&mut self, decimated: &[i32], out: &mut [i32]) {
        for (&d, chunk) in decimated.iter().zip(out.chunks_mut(64)) {
            self.history.copy_within(..7, 1);
            if let Some(newest) = self.history.first_mut() {
                *newest = i64::from(d);
            }
            for (j, y) in chunk.iter_mut().enumerate() {
                let sum: i64 = self
                    .history
                    .iter()
                    .enumerate()
                    .map(|(m, &h)| i64::from(LFE64.get(j + 64 * m).copied().unwrap_or(0)) * h)
                    .sum();
                *y = ((sum + (1 << 22)) >> 23).clamp(-(1 << 23), (1 << 23) - 1) as i32;
            }
        }
    }
}

#[cfg(test)]
mod tests;
