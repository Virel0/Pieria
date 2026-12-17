//! LPC synthesis of subband 2 (9.6.3.5), as `docs/observations/dts-lbr.md` records of ffmpeg's
//! decoder: the first time samples chunk's 8 reflection codes for the pair's first channel give
//! an all-pole filter of order 8, which runs over the subband's samples after their levels, from
//! its 16th sample to the next frame's 16th, in frames whose samples of subband 2 are read. The
//! second channel's samples aren't filtered.

use super::SAMPLES;

/// The filter's order: the codes for each channel.
pub(in crate::lbr) const ORDER: usize = 8;
/// The sample from which a frame's codes take over from the frame before's.
const START: usize = 16;
/// The code of a reflection coefficient of 0.
const ZERO: u8 = 8;

/// Code `code`'s reflection coefficient, as measured for each of the 16: sin((8 − code) · π / 17)
/// up to code 8, sin((8 − code) · π / 15) above it.
fn reflection(code: u8) -> f64 {
    let steps = f64::from(ZERO) - f64::from(code);
    let parts = if code <= ZERO { 17.0 } else { 15.0 };
    (steps * std::f64::consts::PI / parts).sin()
}

/// The direct form coefficients of `codes`' reflection coefficients, by the step-up recursion
/// a_j ← a_j − k_i · a_(i − j), a_i = k_i, so that a sample is its value plus Σ a_k times the
/// sample k before it.
fn direct(codes: &[u8; ORDER]) -> [f32; ORDER] {
    let mut a = [0.0f64; ORDER];
    for (i, &code) in codes.iter().enumerate() {
        let k = reflection(code);
        let before = a;
        for j in 0..i {
            let mirror = before.get(i - 1 - j).copied().unwrap_or(0.0);
            if let Some(v) = a.get_mut(j) {
                *v -= k * mirror;
            }
        }
        if let Some(v) = a.get_mut(i) {
            *v = k;
        }
    }
    a.map(|v| v as f32)
}

/// The filter's state from frame to frame.
#[derive(Debug, Clone, Default)]
pub(super) struct Lpc {
    /// The frame before's coefficients, all 0 where it had no codes.
    before: [f32; ORDER],
    /// Subband 2's last samples, the latest first.
    history: [f32; ORDER],
}

impl Lpc {
    /// Filters `samples`, subband 2 of the first channel after their levels, where `filtered`
    /// (its samples were read): the first 16 with the frame before's coefficients, the rest with
    /// `codes`' (all 0 without codes). Keeps the coefficients and the last samples for the next
    /// frame, filtered or not.
    pub(super) fn run(
        &mut self,
        samples: &mut [f32; SAMPLES],
        codes: Option<&[u8; ORDER]>,
        filtered: bool,
    ) {
        let current = codes.map_or([0.0; ORDER], direct);
        for (n, s) in samples.iter_mut().enumerate() {
            if filtered {
                let a = if n < START { &self.before } else { &current };
                *s += a.iter().zip(&self.history).map(|(a, y)| a * y).sum::<f32>();
            }
            self.history.rotate_right(1);
            if let Some(first) = self.history.first_mut() {
                *first = *s;
            }
        }
        self.before = current;
    }
}

#[cfg(test)]
mod tests;
