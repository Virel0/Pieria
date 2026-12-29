//! The polyphase synthesis filter bank (`docs/observations/mp3-synthesis.md`): each slot's 32
//! subband samples s_k give 32 output samples
//!
//!   y(32t + j) = sum over i < 16 of h(j + 32i) sum over k of s_k(t - i) cos(pi/32 (k + 1/2)(j + 32i + 16)),
//!
//! with h the measured window (`SYNTHESIS_WINDOW` / 2^16). The inner sum is a DCT-II of the
//! subband samples, kept for the last 16 slots.

#[cfg(test)]
use std::f64::consts::PI;
use std::sync::OnceLock;

use crate::lanes::{add, mul, splat};
use crate::tables::synthesis::SYNTHESIS_WINDOW;

/// Slots of history the window reaches.
const SLOTS: usize = 16;

/// One channel's synthesis filter bank: 32 subbands in, sound out, for this crate's decoder and for
/// Musepack's, whose bank is the same.
#[derive(Debug, Clone)]
pub struct Polyphase {
    /// Each of the last 16 slots' 64 cosine sums, in a ring.
    history: [[f32; 64]; SLOTS],
    /// Where the newest slot is.
    newest: usize,
}

impl Default for Polyphase {
    fn default() -> Self {
        Self {
            history: [[0.0; 64]; SLOTS],
            newest: 0,
        }
    }
}

/// The window rearranged by the history slot it weighs: row i holds h(j + 32i), j below 32,
/// negated where (j + 32i) / 64 is odd.
fn window() -> &'static [[f32; 32]; SLOTS] {
    static WINDOW: OnceLock<[[f32; 32]; SLOTS]> = OnceLock::new();
    WINDOW.get_or_init(|| {
        let mut rows = [[0.0f32; 32]; SLOTS];
        for (i, row) in rows.iter_mut().enumerate() {
            let sign = if (i / 2) % 2 == 1 { -1.0 } else { 1.0 };
            for (j, tap) in row.iter_mut().enumerate() {
                let n = j + 32 * i;
                *tap = sign * SYNTHESIS_WINDOW.get(n).copied().unwrap_or(0) as f32 / 65536.0;
            }
        }
        rows
    })
}

impl Polyphase {
    /// Filters one slot of 32 subband samples into 32 output samples.
    #[cfg(test)]
    pub(crate) fn slot(&mut self, subbands: &[f32; 32], out: &mut [f32; 32]) {
        let mut c = *subbands;
        dct32(&mut c);
        self.window(&c, out);
    }

    /// Filters slots of 32 subband samples (a Layer III granule's 18, or layers I and II's
    /// frame's 12 or 36) into 32 output samples each. The sound comes out 481 samples late.
    pub fn granule(&mut self, slots: &[[f32; 32]], out: &mut [f32]) {
        for (slot, out) in slots.iter().zip(out.as_chunks_mut::<32>().0) {
            let mut c = *slot;
            dct32(&mut c);
            self.window(&c, out);
        }
    }

    /// Takes one slot's DCT-II `c` into the history and gives its 32 output samples.
    fn window(&mut self, c: &[f32; 32], out: &mut [f32; 32]) {
        self.newest = (self.newest + SLOTS - 1) % SLOTS;
        if let Some(v) = self.history.get_mut(self.newest) {
            cosine_sums(c, v);
        }
        // Row i weighs the half (i & 1) of the slot i back.
        let mut acc = [0.0f32; 32];
        for (i, row) in window().iter().enumerate() {
            let slot = self.history.get((self.newest + i) % SLOTS);
            if let Some(v) = slot.and_then(|v| v.get(32 * (i & 1)..32 * (i & 1) + 32)) {
                for ((a, w), x) in acc.iter_mut().zip(row).zip(v) {
                    *a += w * x;
                }
            }
        }
        *out = acc;
    }
}

/// The 64 sums V(r) = sum over k of s_k cos(pi/32 (k + 1/2)(r + 16)) from the DCT-II C(u) =
/// sum over k of s_k cos(pi/32 (k + 1/2) u): C(r + 16) below r = 16, 0 at 16, -C(48 - r) up to
/// 48 and -C(r - 48) above, into `v`.
fn cosine_sums(c: &[f32; 32], v: &mut [f32; 64]) {
    let (low, high) = c.split_at(16);
    let (first, rest) = v.split_at_mut(16);
    first.copy_from_slice(high);
    // rest[0] is V(16) = 0; V(17..=48) = -C(31..=0); V(49..64) = -C(1..16).
    let (zero, rest) = rest.split_at_mut(1);
    zero.fill(0.0);
    let (middle, top) = rest.split_at_mut(32);
    for (out, x) in middle.iter_mut().zip(c.iter().rev()) {
        *out = -x;
    }
    for (out, x) in top.iter_mut().zip(low.iter().skip(1)) {
        *out = -x;
    }
}

/// The DCT-IV matrices the DCT-II's halving uses, cos(pi/M (k + 1/2)(u + 1/2)) for M of 16, 8,
/// 4 and 2, each by k then u.
struct Quarters {
    m16: [[f32; 16]; 16],
    m8: [[f32; 8]; 8],
    m4: [[f32; 4]; 4],
    m2: [[f32; 2]; 2],
}

fn dct4_matrix<const M: usize>() -> [[f32; M]; M] {
    let mut m = [[0.0f32; M]; M];
    for (k, column) in m.iter_mut().enumerate() {
        for (u, c) in column.iter_mut().enumerate() {
            *c = (std::f64::consts::PI / M as f64 * (k as f64 + 0.5) * (u as f64 + 0.5)).cos()
                as f32;
        }
    }
    m
}

fn quarters() -> &'static Quarters {
    static QUARTERS: OnceLock<Quarters> = OnceLock::new();
    QUARTERS.get_or_init(|| Quarters {
        m16: dct4_matrix(),
        m8: dct4_matrix(),
        m4: dct4_matrix(),
        m2: dct4_matrix(),
    })
}

/// A DCT-IV through its matrix, as a sum of columns, four outputs at a time: M is a multiple of
/// four, or two.
/// Never inlined: beside `weave`, which takes the outputs one by one, the compiler undoes the
/// vectors (`docs/benchmarks/2026-12-25-audio-decode-speed.md`).
#[inline(never)]
fn dct4<const M: usize>(x: &[f32; M], m: &[[f32; M]; M]) -> [f32; M] {
    let mut out = [0.0f32; M];
    for (&v, column) in x.iter().zip(m) {
        let (outs, rest) = out.as_chunks_mut::<4>();
        let (columns, last) = column.as_chunks::<4>();
        for (o, c) in outs.iter_mut().zip(columns) {
            *o = add(*o, mul(splat(v), *c));
        }
        for (o, c) in rest.iter_mut().zip(last) {
            *o += v * c;
        }
    }
    out
}

/// Halves a DCT-II of 2M points: with g(k) = x(k) + x(2M - 1 - k) and d(k) = x(k) - x(2M - 1 -
/// k), X(2u) is the M-point DCT-II of g and X(2u + 1) the M-point DCT-IV of d, as the cosines
/// of k and 2M - 1 - k are equal at even u and opposite at odd u.
fn halve<const M: usize>(x: &[f32], g: &mut [f32; M], d: &mut [f32; M]) {
    let (low, high) = x.split_at(M.min(x.len()));
    for (((gk, dk), &a), &b) in g
        .iter_mut()
        .zip(d.iter_mut())
        .zip(low)
        .zip(high.iter().rev())
    {
        *gk = a + b;
        *dk = a - b;
    }
}

/// Interleaves the even outputs `even` and the odd outputs `odd` into `out`.
fn weave(even: &[f32], odd: &[f32], out: &mut [f32]) {
    for (pair, (&e, &o)) in out
        .as_chunks_mut::<2>()
        .0
        .iter_mut()
        .zip(even.iter().zip(odd))
    {
        *pair = [e, o];
    }
}

/// An unscaled DCT-II in place, X(u) = sum over k of x(k) cos(pi/32 (k + 1/2) u), halved down
/// to two points (`halve`), the odd halves through their DCT-IV matrices.
pub(crate) fn dct32(x: &mut [f32; 32]) {
    let q = quarters();
    let (mut g16, mut d16) = ([0.0f32; 16], [0.0f32; 16]);
    halve(x, &mut g16, &mut d16);
    let (mut g8, mut d8) = ([0.0f32; 8], [0.0f32; 8]);
    halve(&g16, &mut g8, &mut d8);
    let (mut g4, mut d4) = ([0.0f32; 4], [0.0f32; 4]);
    halve(&g8, &mut g4, &mut d4);
    let (mut g2, mut d2) = ([0.0f32; 2], [0.0f32; 2]);
    halve(&g4, &mut g2, &mut d2);
    let [a, b] = g2;
    // The two-point DCT-II: x0 + x1, and (x0 - x1) cos(pi/4).
    let e2 = [a + b, (a - b) * std::f32::consts::FRAC_1_SQRT_2];
    let mut e4 = [0.0f32; 4];
    weave(&e2, &dct4(&d2, &q.m2), &mut e4);
    let mut e8 = [0.0f32; 8];
    weave(&e4, &dct4(&d4, &q.m4), &mut e8);
    let mut e16 = [0.0f32; 16];
    weave(&e8, &dct4(&d8, &q.m8), &mut e16);
    weave(&e16, &dct4(&d16, &q.m16), x);
}

#[cfg(test)]
mod tests;
