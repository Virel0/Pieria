//! The forward transform: a frame's 2048 samples, windowed as the decoder windows them
//! (`docs/observations/aac-tables.md`, "Windows"), become 1024 lines, or eight short windows'
//! 128 lines each. The decoder's inverse takes line k to w(n) cos(pi/M (n + 1/2 + M/2)
//! (k + 1/2)) unscaled (M = N/2); the forward transform is the same kernel summed over n,
//!
//!   X(k) = sum over n of w(n) x(n) cos(pi/M (n + 1/2 + M/2) (k + 1/2)),
//!
//! and windowed overlap-add of the two gives M x / 2 back, so the lines are X / 512 in both
//! block sizes: a short window's lines then come out eight times smaller than its inverse
//! transform needs, which the decoder's factor of eight for short windows (`tables::SHORT_GAIN`)
//! puts back. The kernel's cosine, as a function
//! of m = n + M/2, is odd about m = M - 1/2 and changes sign every 2M, so the 2M windowed samples
//! fold into M values u, and X is their DCT-IV. The DCT-IV comes out of the decoder's inverse
//! transform (Vorbis's), whose output holds it: y(n) = -v(3M/2 - 1 - n) for n from M/2 to 3M/2.

use pieria_vorbis::{Imdct, ImdctWork};

use crate::synth::rising;

/// Samples a frame's transform takes.
pub(crate) const SPAN: usize = 2048;
/// Lines a frame gives.
pub(crate) const LINES: usize = 1024;
/// Where the first short window starts in the span, and how far apart they are.
pub(crate) const SHORT_START: usize = 448;
pub(crate) const SHORT_STEP: usize = 128;

/// The window sequences.
pub(crate) const LONG: u8 = 0;
pub(crate) const START: u8 = 1;
pub(crate) const SHORT: u8 = 2;
pub(crate) const STOP: u8 = 3;

/// The window shape written: 1, the Kaiser-Bessel-derived window, in every frame. Its far side
/// lobes fall faster than the sine window's, so a tone spreads over fewer lines: on tones and the
/// band signal it lowered the noise-to-mask ratio by 10 to 22 dB at the same bit rates
/// (`docs/decisions/aac-encoder.md`).
pub(crate) const SHAPE: usize = 1;

/// The transforms and their work space.
#[derive(Debug)]
pub(crate) struct Transform {
    long: Imdct,
    short: Imdct,
    work: ImdctWork,
    /// The windowed samples, the folded values and the inverse transform's output.
    z: Vec<f32>,
    u: Vec<f32>,
    y: Vec<f32>,
}

impl Default for Transform {
    fn default() -> Self {
        Self {
            long: Imdct::new(SPAN),
            short: Imdct::new(2 * SHORT_STEP),
            work: ImdctWork::default(),
            z: vec![0.0; SPAN],
            u: vec![0.0; LINES],
            y: vec![0.0; SPAN],
        }
    }
}

/// The window of sequence `sequence` at sample `n` of the span, for a long, start or stop frame.
fn long_window(sequence: u8, n: usize) -> f32 {
    let long = rising(true, SHAPE);
    let short = rising(false, SHAPE);
    let at = |half: &[f32], i: usize| half.get(i).copied().unwrap_or(0.0);
    if n < LINES {
        match (sequence, n) {
            (STOP, 0..448) => 0.0,
            (STOP, 448..576) => at(short, n - 448),
            (STOP, _) => 1.0,
            _ => at(long, n),
        }
    } else {
        let back = SPAN - 1 - n;
        match (sequence, n - LINES) {
            (START, 0..448) => 1.0,
            (START, 448..576) => at(short, 575 - (n - LINES)),
            (START, _) => 0.0,
            _ => at(long, back),
        }
    }
}

impl Transform {
    /// The lines of `span` (2048 samples) under a long, start or stop window.
    pub(crate) fn long(&mut self, span: &[f32], sequence: u8, out: &mut [f32]) {
        for (n, (z, &x)) in self.z.iter_mut().zip(span).enumerate() {
            *z = x * long_window(sequence, n);
        }
        fold(&self.z, &mut self.u);
        dct4(&self.long, &self.u, &mut self.y, &mut self.work, out);
    }

    /// The eight short windows' lines of `span` (2048 samples), window j's at 128 j in `out`.
    pub(crate) fn short(&mut self, span: &[f32], out: &mut [f32]) {
        let half = rising(false, SHAPE);
        let m = SHORT_STEP;
        for j in 0..8 {
            let at = SHORT_START + SHORT_STEP * j;
            let samples = span.get(at..at + 2 * m).unwrap_or_default();
            let z = self.z.get_mut(..2 * m).unwrap_or_default();
            for (i, (z, &x)) in z.iter_mut().zip(samples).enumerate() {
                let w = if i < m {
                    half.get(i)
                } else {
                    half.get(2 * m - 1 - i)
                };
                *z = x * w.copied().unwrap_or(0.0);
            }
            let (z, u) = (
                self.z.get(..2 * m).unwrap_or_default(),
                self.u.get_mut(..m).unwrap_or_default(),
            );
            fold(z, u);
            let lines = out.get_mut(m * j..m * (j + 1)).unwrap_or_default();
            let u = self.u.get(..m).unwrap_or_default();
            let y = self.y.get_mut(..2 * m).unwrap_or_default();
            dct4(&self.short, u, y, &mut self.work, lines);
        }
    }
}

/// Folds 2M windowed samples `z` into the M values `u` whose DCT-IV is their transform.
fn fold(z: &[f32], u: &mut [f32]) {
    let m = u.len();
    let (h, q) = (m / 2, 3 * m / 2);
    for (j, u) in u.iter_mut().enumerate() {
        let back = z.get(q - 1 - j).copied().unwrap_or(0.0);
        *u = if j < h {
            -z.get(q + j).copied().unwrap_or(0.0) - back
        } else {
            z.get(j - h).copied().unwrap_or(0.0) - back
        };
    }
}

/// The DCT-IV of the M values `u`, over 512, into `out`, through `imdct` (of 2M samples) and
/// its output `y`.
fn dct4(imdct: &Imdct, u: &[f32], y: &mut [f32], work: &mut ImdctWork, out: &mut [f32]) {
    let m = u.len();
    imdct.inverse(u, y, work);
    let scale = -2.0 / LINES as f32;
    for (j, o) in out.iter_mut().enumerate().take(m) {
        *o = scale * y.get(3 * m / 2 - 1 - j).copied().unwrap_or(0.0);
    }
}

#[cfg(test)]
mod tests;
