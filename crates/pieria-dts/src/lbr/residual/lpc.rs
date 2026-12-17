//! LPC synthesis of subbands 0 to 2 (9.6.3.5), as `docs/observations/dts-lbr.md` records of
//! ffmpeg's decoder: each set of 8 reflection codes gives an all-pole filter of order 8, which
//! runs over a subband's samples after their levels, in frames whose samples of that subband are
//! read. A frame's sets share out its samples from the 16th to the next frame's 16th: subband 2
//! has one, for the first channel only, subbands 0 and 1 one for each half of the frame in each
//! channel. Filters with poles near the unit circle carry single precision's rounding on so far
//! that neither decoder gives the exact filter's output, and some diverge: frames that use them
//! aren't taken as matching ffmpeg's (`docs/decisions/dts-lbr.md`).

use super::SAMPLES;

/// The filter's order: the codes for each channel.
pub(in crate::lbr) const ORDER: usize = 8;
/// The sample from which a frame's codes take over from the frame before's.
const START: usize = 16;
/// The code of a reflection coefficient of 0.
const ZERO: u8 = 8;
/// The most a filtered sample may reach, about 20 times the largest sample a subband can be read
/// as (0.78: 1.3125 at level 55). Past it the filter has diverged in single precision: the
/// frame keeps its samples as read and the filter starts over.
const BOUND: f32 = 16.0;
/// The most [`drift`] a code set may have in a frame that matches ffmpeg's decoder: above it,
/// the two decoders' rounding sets them further apart than the tests allow (measured, in the
/// decision).
const DRIFT: f64 = 1e-6;
/// The impulse response samples [`drift`] sums.
const RESPONSE: usize = 1024;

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
fn direct(codes: &[u8; ORDER]) -> [f64; ORDER] {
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
    a
}

/// How far single precision's rounding is expected to carry a filter's output from the exact
/// filter's, as a share of its RMS: 2^−24 · Σ |a_k| · √(Σ h_n²), h being the filter's impulse
/// response over [`RESPONSE`] samples, infinite where it diverges. Each sample's rounding is
/// about 2^−24 of the products it sums, and the filter carries it on as it does its input.
fn drift(a: &[f64; ORDER]) -> f64 {
    let mut h = [0.0f64; ORDER];
    if let Some(first) = h.first_mut() {
        *first = 1.0;
    }
    let mut energy = 1.0;
    for _ in 1..RESPONSE {
        let v: f64 = a.iter().zip(&h).map(|(a, y)| a * y).sum();
        energy += v * v;
        if !energy.is_finite() {
            return f64::INFINITY;
        }
        h.rotate_right(1);
        if let Some(first) = h.first_mut() {
            *first = v;
        }
    }
    let gain: f64 = a.iter().map(|v| v.abs()).sum();
    f64::from(f32::EPSILON) / 2.0 * gain * energy.sqrt()
}

/// The most code sets a frame has for a subband and channel: one for each half of the frame.
pub(super) const SETS: usize = 2;

/// The filter's state from frame to frame.
#[derive(Debug, Clone, Default)]
pub(super) struct Lpc {
    /// The frame before's last coefficients, all 0 where it had no codes.
    before: [f32; ORDER],
    /// Their [`drift`].
    before_drift: f64,
    /// The subband's last samples, the latest first.
    history: [f32; ORDER],
}

impl Lpc {
    /// Filters a subband's `samples` after their levels where `filtered` (its samples were
    /// read): the first 16 with the frame before's last coefficients, the rest shared out
    /// evenly between `sets`, the frame's code sets in order, at most [`SETS`] (all 0 for a set
    /// not read). Keeps the last set's coefficients and the last samples for the next frame,
    /// filtered or not. Whether the samples are as ffmpeg's decoder gives them: not where a set
    /// used past [`DRIFT`], or where a sample passed [`BOUND`], which leaves the samples as
    /// read and starts the filter over.
    pub(super) fn run(
        &mut self,
        samples: &mut [f32; SAMPLES],
        sets: &[Option<[u8; ORDER]>],
        filtered: bool,
    ) -> bool {
        let mut current = [[0.0f32; ORDER]; SETS];
        let mut drifts = [0.0f64; SETS];
        for ((a, d), codes) in current.iter_mut().zip(&mut drifts).zip(sets) {
            if let Some(codes) = codes {
                let exact = direct(codes);
                *a = exact.map(|v| v as f32);
                *d = drift(&exact);
            }
        }
        let count = sets.len().clamp(1, SETS);
        let span = SAMPLES / count;
        let read = *samples;
        let mut diverged = false;
        for (n, s) in samples.iter_mut().enumerate() {
            if filtered {
                let a = match n.checked_sub(START) {
                    Some(i) => current.get(i / span).unwrap_or(&self.before),
                    None => &self.before,
                };
                *s += a.iter().zip(&self.history).map(|(a, y)| a * y).sum::<f32>();
                if s.is_nan() || s.abs() > BOUND {
                    diverged = true;
                    break;
                }
            }
            self.history.rotate_right(1);
            if let Some(first) = self.history.first_mut() {
                *first = *s;
            }
        }
        let worst = drifts
            .iter()
            .take(count)
            .fold(self.before_drift, |w, &d| w.max(d));
        self.before = current.get(count - 1).copied().unwrap_or([0.0; ORDER]);
        self.before_drift = drifts.get(count - 1).copied().unwrap_or(0.0);
        if diverged {
            *samples = read;
            *self = Self::default();
            return false;
        }
        !filtered || worst <= DRIFT
    }
}

#[cfg(test)]
mod tests;
