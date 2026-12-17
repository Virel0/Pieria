//! LPC synthesis of subbands 0 to 2 (9.6.3.5), as `docs/observations/dts-lbr.md` records of
//! ffmpeg's decoder: each set of 8 reflection codes gives an all-pole filter of order 8, which
//! runs over a subband's samples after their levels, in frames whose samples of that subband are
//! read. A frame's sets share out its samples from the 16th to the next frame's 16th: subband 2
//! has one, for the first channel only, subbands 0 and 1 one for each half of the frame in each
//! channel.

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

/// The most code sets a frame has for a subband and channel: one for each half of the frame.
pub(super) const SETS: usize = 2;

/// The filter's state from frame to frame.
#[derive(Debug, Clone, Default)]
pub(super) struct Lpc {
    /// The frame before's last coefficients, all 0 where it had no codes.
    before: [f32; ORDER],
    /// The subband's last samples, the latest first.
    history: [f32; ORDER],
}

impl Lpc {
    /// Filters a subband's `samples` after their levels where `filtered` (its samples were
    /// read): the first 16 with the frame before's last coefficients, the rest shared out
    /// evenly between `sets`, the frame's code sets in order, at most [`SETS`] (all 0 for a set
    /// not read). Keeps the last set's coefficients and the last samples for the next frame,
    /// filtered or not.
    pub(super) fn run(
        &mut self,
        samples: &mut [f32; SAMPLES],
        sets: &[Option<[u8; ORDER]>],
        filtered: bool,
    ) {
        let mut current = [[0.0f32; ORDER]; SETS];
        for (a, codes) in current.iter_mut().zip(sets) {
            *a = codes.as_ref().map_or([0.0; ORDER], direct);
        }
        let count = sets.len().clamp(1, SETS);
        let span = SAMPLES / count;
        for (n, s) in samples.iter_mut().enumerate() {
            if filtered {
                let a = match n.checked_sub(START) {
                    Some(i) => current.get(i / span).unwrap_or(&self.before),
                    None => &self.before,
                };
                *s += a.iter().zip(&self.history).map(|(a, y)| a * y).sum::<f32>();
            }
            self.history.rotate_right(1);
            if let Some(first) = self.history.first_mut() {
                *first = *s;
            }
        }
        self.before = current.get(count - 1).copied().unwrap_or([0.0; ORDER]);
    }
}

#[cfg(test)]
mod tests;
