//! The forward transform of ETSI TS 102 366, 7.2.3: 512 samples, windowed by table 6.33's
//! window used back to back, become 256 coefficients, through one 512-point transform or two
//! 256-point ones whose coefficients are interleaved, as the decoder's inverse (6.9.4) takes
//! them.
//!
//! 7.2.3.2 defines `X[k] = −2/N · Σ x[n]·cos(2π/4N·(2n + 1)(2k + 1) + π/4·(2k + 1)(1 + α))`,
//! with α −1, 0 and +1 for the first short, the long and the second short transform. Its phase
//! is `2π/N·(k + ½)(n + s + ½)` with `s = N(1 + α)/4`, and the cosine of that, as a function of
//! `m = n + s`, is a DCT-IV basis function of size N/2 on `0 ≤ m < N/2`, odd about `N − ½`
//! and changing sign every N. So each transform folds its N samples into N/2 by those
//! symmetries, then takes a DCT-IV of them through an N/8-point complex FFT.

use crate::fft::Fft;
use crate::imdct::{BLOCK, kbd_window};

/// The samples one block's transform takes.
pub(crate) const WINDOW: usize = 2 * BLOCK;

/// The forward transforms' tables and work buffers.
#[derive(Debug, Clone)]
pub(crate) struct Mdct {
    /// The 512-point window.
    window: [f32; WINDOW],
    /// The long transform's DCT-IV of 256 points, and the short ones' of 128.
    long: Dct4,
    short: Dct4,
}

impl Default for Mdct {
    fn default() -> Self {
        Self::new()
    }
}

impl Mdct {
    /// The tables.
    pub(crate) fn new() -> Self {
        let rising = kbd_window();
        let window = std::array::from_fn(|n| {
            let i = if n < BLOCK { n } else { WINDOW - 1 - n };
            rising.get(i).copied().unwrap_or(0.0) as f32
        });
        Self {
            window,
            long: Dct4::new(BLOCK, -2.0 / WINDOW as f64),
            short: Dct4::new(BLOCK / 2, -2.0 / BLOCK as f64),
        }
    }

    /// Transforms the 512 samples `x` into the 256 coefficients `out`: one long transform, or
    /// with `short` two short ones interleaved, the first's in the even places.
    pub(crate) fn run(&mut self, x: &[f32; WINDOW], short: bool, out: &mut [f32; BLOCK]) {
        let mut w = [0f32; WINDOW];
        for ((w, &s), &k) in w.iter_mut().zip(x).zip(&self.window) {
            *w = s * k;
        }
        let quarter = |from: usize| w.get(from..from + BLOCK / 2).unwrap_or_default();
        if short {
            // The first short transform's phase is shifted by 0 samples, the second's by 128
            // (α −1 and +1): u[j] = x[j] − x[255 − j], and u[j] = −x[127 − j] − x[128 + j].
            let mut folded = [0f32; BLOCK / 2];
            let mut coefficients = [0f32; BLOCK / 2];
            let pairs = quarter(0).iter().zip(quarter(128).iter().rev());
            for (u, (&a, &b)) in folded.iter_mut().zip(pairs) {
                *u = a - b;
            }
            self.short.run(&folded, &mut coefficients);
            for (o, &v) in out.iter_mut().step_by(2).zip(&coefficients) {
                *o = v;
            }
            let pairs = quarter(256).iter().rev().zip(quarter(384));
            for (u, (&a, &b)) in folded.iter_mut().zip(pairs) {
                *u = -a - b;
            }
            self.short.run(&folded, &mut coefficients);
            for (o, &v) in out.iter_mut().skip(1).step_by(2).zip(&coefficients) {
                *o = v;
            }
        } else {
            // The long transform's by 128: u[j] = −x[384 + j] − x[383 − j] below 128, and
            // x[j − 128] − x[383 − j] from 128 on.
            let mut folded = [0f32; BLOCK];
            let (low, high) = folded.split_at_mut(BLOCK / 2);
            let pairs = quarter(384).iter().zip(quarter(256).iter().rev());
            for (u, (&a, &b)) in low.iter_mut().zip(pairs) {
                *u = -a - b;
            }
            let pairs = quarter(0).iter().zip(quarter(128).iter().rev());
            for (u, (&a, &b)) in high.iter_mut().zip(pairs) {
                *u = a - b;
            }
            self.long.run(&folded, out);
        }
    }
}

/// A DCT-IV of `M` points, `X[k] = scale · Σ u[n]·cos(π/M·(n + ½)(k + ½))`, through an
/// M/2-point complex FFT: `t[n] = (u[2n] + i·u[M − 1 − 2n])·e^(−iπ(4n + 1)/4M)`, its FFT `V`,
/// `Y[k] = V[k]·e^(−iπk/M)`, then `X[2k] = Re Y[k]` and `X[M − 1 − 2k] = −Im Y[k]`.
#[derive(Debug, Clone)]
struct Dct4 {
    fft: Fft,
    /// The twiddle before the FFT, by the FFT's input place.
    pre: Vec<(u16, f32, f32)>,
    /// The twiddle after it, the scale folded in.
    post: Vec<(f32, f32)>,
    re: Vec<f32>,
    im: Vec<f32>,
}

impl Dct4 {
    fn new(m: usize, scale: f64) -> Self {
        let half = m / 2;
        let fft = Fft::new(half);
        let mut pre = vec![(0u16, 0.0, 0.0); half];
        for n in 0..half {
            let a = -std::f64::consts::PI * (4 * n + 1) as f64 / (4 * m) as f64;
            if let Some(slot) = pre.get_mut(fft.place(n)) {
                *slot = (n as u16, a.cos() as f32, a.sin() as f32);
            }
        }
        let post = (0..half)
            .map(|k| {
                let a = -std::f64::consts::PI * k as f64 / m as f64;
                ((scale * a.cos()) as f32, (scale * a.sin()) as f32)
            })
            .collect();
        Self {
            fft,
            pre,
            post,
            re: vec![0.0; half],
            im: vec![0.0; half],
        }
    }

    /// The transform of `u` into `out`, both of `M` points.
    fn run(&mut self, u: &[f32], out: &mut [f32]) {
        let m = u.len();
        let at = |i: usize| u.get(i).copied().unwrap_or(0.0);
        for ((r, i), &(n, c, s)) in self.re.iter_mut().zip(self.im.iter_mut()).zip(&self.pre) {
            let n = usize::from(n);
            let (a, b) = (at(2 * n), at(m - 1 - 2 * n));
            (*r, *i) = (a * c - b * s, a * s + b * c);
        }
        // The table's FFT is the inverse one; with real and imaginary parts swapped on the way
        // in and out, it computes the forward one.
        self.fft.run(&mut self.im, &mut self.re);
        let values = self.re.iter().zip(&self.im).zip(&self.post);
        for (k, ((&r, &i), &(c, s))) in values.enumerate() {
            let (yr, yi) = (r * c - i * s, r * s + i * c);
            if let Some(o) = out.get_mut(2 * k) {
                *o = yr;
            }
            if let Some(o) = out.get_mut(m - 1 - 2 * k) {
                *o = -yi;
            }
        }
    }
}

#[cfg(test)]
mod tests;
