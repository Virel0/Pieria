//! The polyphase synthesis filter bank (`docs/observations/mp3-synthesis.md`): each slot's 32
//! subband samples s_k give 32 output samples
//!
//!   y(32t + j) = sum over i < 16 of h(j + 32i) sum over k of s_k(t - i) cos(pi/32 (k + 1/2)(j + 32i + 16)),
//!
//! with h the measured window (`SYNTHESIS_WINDOW` / 2^16). The inner sum is a DCT-II of the
//! subband samples, kept for the last 16 slots.

use std::f64::consts::PI;
use std::sync::OnceLock;

use crate::tables::synthesis::SYNTHESIS_WINDOW;

/// Slots of history the window reaches.
const SLOTS: usize = 16;

/// One channel's filter bank history.
#[derive(Debug, Clone)]
pub(crate) struct Polyphase {
    /// Each slot's 64 cosine sums, newest first, the 16 slots kept twice over so the window's
    /// reach is one run.
    history: Vec<f32>,
    /// Where the newest slot is.
    newest: usize,
}

impl Default for Polyphase {
    fn default() -> Self {
        Self {
            history: vec![0.0; 2 * SLOTS * 64],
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
    pub(crate) fn slot(&mut self, subbands: &[f32; 32], out: &mut [f32]) {
        let mut c = *subbands;
        dct32(&mut c);
        self.newest = (self.newest + SLOTS - 1) % SLOTS;
        let v = cosine_sums(&c);
        for copy in [self.newest, self.newest + SLOTS] {
            if let Some(dst) = self.history.get_mut(copy * 64..copy * 64 + 64) {
                dst.copy_from_slice(&v);
            }
        }
        out.iter_mut().for_each(|o| *o = 0.0);
        for (i, row) in window().iter().enumerate() {
            let at = (self.newest + i) * 64 + 32 * (i & 1);
            if let Some(v) = self.history.get(at..at + 32) {
                for ((o, w), x) in out.iter_mut().zip(row).zip(v) {
                    *o += w * x;
                }
            }
        }
    }
}

/// The 64 sums V(r) = sum over k of s_k cos(pi/32 (k + 1/2)(r + 16)) from the DCT-II C(u) =
/// sum over k of s_k cos(pi/32 (k + 1/2) u): C(r + 16) below r = 16, 0 at 16, -C(48 - r) up to
/// 48 and -C(r - 48) above.
fn cosine_sums(c: &[f32; 32]) -> [f32; 64] {
    let mut v = [0.0f32; 64];
    let (low, high) = c.split_at(16);
    let (first, rest) = v.split_at_mut(16);
    first.copy_from_slice(high);
    // rest[0] is V(16) = 0; V(17..=48) = -C(31..=0); V(49..64) = -C(1..16).
    if let Some(middle) = rest.get_mut(1..33) {
        for (out, x) in middle.iter_mut().zip(c.iter().rev()) {
            *out = -x;
        }
    }
    if let Some(top) = rest.get_mut(33..48) {
        for (out, x) in top.iter_mut().zip(low.iter().skip(1)) {
            *out = -x;
        }
    }
    v
}

/// cos(pi/32 (k + 1/2) u), by k then u: the DCT-II's columns.
fn columns() -> &'static [[f32; 32]; 32] {
    static COLUMNS: OnceLock<[[f32; 32]; 32]> = OnceLock::new();
    COLUMNS.get_or_init(|| {
        let mut columns = [[0.0f32; 32]; 32];
        for (k, column) in columns.iter_mut().enumerate() {
            for (u, c) in column.iter_mut().enumerate() {
                *c = (PI / 32.0 * (k as f64 + 0.5) * u as f64).cos() as f32;
            }
        }
        columns
    })
}

/// An unscaled DCT-II in place, X(u) = sum over k of x(k) cos(pi/32 (k + 1/2) u), as a sum of
/// columns, leaving out the subbands that are zero (often the upper half).
pub(crate) fn dct32(x: &mut [f32; 32]) {
    let mut out = [0.0f32; 32];
    for (&v, column) in x.iter().zip(columns()) {
        if v != 0.0 {
            for (o, c) in out.iter_mut().zip(column) {
                *o += v * c;
            }
        }
    }
    *x = out;
}

#[cfg(test)]
mod tests;
