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
const DRIFT: f64 = 3e-7;
/// The most a filtered frame's samples may stray from the exact filter's (run alongside in double
/// precision), as a share of their RMS, in a frame that matches ffmpeg's decoder: past it, error
/// carried over from a frame past [`DRIFT`] still sounds (measured, in the decision).
const CARRIED: f64 = 1e-4;
/// The [`drift`] past which a filter is taken as diverged, in ffmpeg's decoder if not in Pieria:
/// its rounding is as large as its output. Every code 0, at 31, makes ffmpeg's output grow
/// about 200 times a frame. A guard measurement can't tell from its absence: ffmpeg's filter
/// grows where Pieria's does, which passes [`BOUND`] first (`docs/observations/dts-lbr.md`).
const UNSTABLE: f64 = 1.0;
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
/// sample k before it. In single precision, each step a fused multiply-add: of the arithmetic
/// measured, the closest to ffmpeg's decoder's (`docs/observations/dts-lbr.md`).
fn direct(codes: &[u8; ORDER]) -> [f32; ORDER] {
    let mut a = [0.0f32; ORDER];
    for (i, &code) in codes.iter().enumerate() {
        let k = reflection(code) as f32;
        let before = a;
        for j in 0..i {
            let mirror = before.get(i - 1 - j).copied().unwrap_or(0.0);
            if let Some(v) = a.get_mut(j) {
                *v = (-k).mul_add(mirror, *v);
            }
        }
        if let Some(v) = a.get_mut(i) {
            *v = k;
        }
    }
    a
}

/// The same coefficients in double precision, the exact filter's to within its rounding.
fn exact(codes: &[u8; ORDER]) -> [f64; ORDER] {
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
    /// The frame before's last coefficients of the exact filter, in double precision.
    exact_before: [f64; ORDER],
    /// The exact filter's last samples, the latest first.
    exact_history: [f64; ORDER],
    /// Whether ffmpeg's decoder's filter memory may hold a diverged filter's values: from a
    /// divergence until a frame whose samples aren't filtered replaces them. Filtering with codes
    /// 8 doesn't, as their 0 times NaN stays NaN.
    diverged: bool,
}

impl Lpc {
    /// A filter with nothing held, but that remembers a divergence: how ffmpeg's decoder clears
    /// its filter memory when the stream's header changes isn't measured.
    pub(super) fn cleared(&self) -> Self {
        Self {
            diverged: self.diverged,
            ..Self::default()
        }
    }

    /// Filters a subband's `samples` after their levels where `filtered` (its samples were
    /// read): the first 16 with the frame before's last coefficients, the rest shared out
    /// evenly between `sets`, the frame's code sets in order, at most [`SETS`] (all 0 for a set
    /// not read). Keeps the last set's coefficients and the last samples for the next frame,
    /// filtered or not. Whether the samples are as ffmpeg's decoder gives them: not where a set
    /// used is past [`DRIFT`], nor where a sample passes [`BOUND`], which leaves the samples as
    /// read and starts the filter over, nor in filtered frames after that until a frame isn't
    /// filtered.
    pub(super) fn run(
        &mut self,
        samples: &mut [f32; SAMPLES],
        sets: &[Option<[u8; ORDER]>],
        filtered: bool,
    ) -> bool {
        let mut current = [[0.0f32; ORDER]; SETS];
        let mut exacts = [[0.0f64; ORDER]; SETS];
        let mut drifts = [0.0f64; SETS];
        for (((a, e), d), codes) in current
            .iter_mut()
            .zip(&mut exacts)
            .zip(&mut drifts)
            .zip(sets)
        {
            if let Some(codes) = codes {
                *a = direct(codes);
                *e = exact(codes);
                *d = drift(e);
            }
        }
        let count = sets.len().clamp(1, SETS);
        let span = SAMPLES / count;
        let read = *samples;
        let (mut diverged, mut stray, mut energy) = (false, 0.0f64, 0.0f64);
        for (n, s) in samples.iter_mut().enumerate() {
            let mut y = f64::from(*s);
            if filtered {
                let set = n.checked_sub(START).map(|i| i / span);
                let a = set.and_then(|k| current.get(k)).unwrap_or(&self.before);
                let e = set
                    .and_then(|k| exacts.get(k))
                    .unwrap_or(&self.exact_before);
                *s += a.iter().zip(&self.history).map(|(a, y)| a * y).sum::<f32>();
                y += e
                    .iter()
                    .zip(&self.exact_history)
                    .map(|(e, y)| e * y)
                    .sum::<f64>();
                if s.is_nan() || s.abs() > BOUND {
                    diverged = true;
                    break;
                }
                stray = stray.max((f64::from(*s) - y).abs());
                energy += y * y;
            }
            self.history.rotate_right(1);
            self.exact_history.rotate_right(1);
            if let (Some(first), Some(exact)) =
                (self.history.first_mut(), self.exact_history.first_mut())
            {
                (*first, *exact) = (*s, y);
            }
        }
        let worst = drifts
            .iter()
            .take(count)
            .fold(self.before_drift, |w, &d| w.max(d));
        let last = count - 1;
        self.before = current.get(last).copied().unwrap_or([0.0; ORDER]);
        self.exact_before = exacts.get(last).copied().unwrap_or([0.0; ORDER]);
        self.before_drift = drifts.get(last).copied().unwrap_or(0.0);
        if diverged {
            *samples = read;
            *self = Self {
                diverged: true,
                ..Self::default()
            };
            return false;
        }
        if !filtered {
            self.diverged = false;
            return true;
        }
        let matching = !self.diverged && worst <= DRIFT;
        self.diverged |= worst > UNSTABLE;
        let rms = (energy / SAMPLES as f64).sqrt();
        matching && stray <= CARRIED * rms
    }
}

#[cfg(test)]
mod tests;
