//! The inverse modified discrete cosine transform Vorbis I (4.3.7) takes from Sporer,
//! Brandenburg and Edler: N/2 coefficients X give N samples
//!
//!   y(n) = sum over k of X(k) cos(pi/(N/2) (n + 1/2 + N/4) (k + 1/2)),
//!
//! with no scaling. It's worked out through a DCT-IV of N/2 points, unfolded into the N
//! samples, and the DCT-IV through a complex FFT of N/4 points between two rotations.

use std::f64::consts::PI;

use crate::fft::Fft;

/// The transform for one block size.
#[derive(Debug, Clone)]
pub(crate) struct Imdct {
    /// N, the block size.
    n: usize,
    /// The rotation before the FFT, e^(i pi j / M) for j below N/4, M = N/2.
    pre: Vec<(f32, f32)>,
    /// The rotation after it, e^(i pi (k + 1/4) / M).
    post: Vec<(f32, f32)>,
    /// The FFT of N/4 points.
    fft: Fft,
    /// Where each FFT input goes, by bit reversal.
    order: Vec<u32>,
}

/// What a transform works in, reused from block to block.
#[derive(Debug, Default, Clone)]
pub(crate) struct Work {
    re: Vec<f32>,
    im: Vec<f32>,
}

impl Imdct {
    /// The transform of block size `n`, a power of two from 64 up.
    pub(crate) fn new(n: usize) -> Self {
        let m = n / 2;
        let l = n / 4;
        let angle = |a: f64| (a.cos() as f32, a.sin() as f32);
        let pre = (0..l).map(|j| angle(PI * j as f64 / m as f64)).collect();
        let post = (0..l)
            .map(|k| angle(PI * (k as f64 + 0.25) / m as f64))
            .collect();
        let bits = l.trailing_zeros();
        let order = (0..l as u32)
            .map(|i| i.reverse_bits() >> (32 - bits))
            .collect();
        Self {
            n,
            pre,
            post,
            fft: Fft::new(l),
            order,
        }
    }

    /// Transforms the N/2 coefficients `input` into the N samples `output`.
    pub(crate) fn inverse(&self, input: &[f32], output: &mut [f32], work: &mut Work) {
        let m = self.n / 2;
        let l = self.n / 4;
        work.re.resize(l, 0.0);
        work.im.resize(l, 0.0);
        // Rotate (X(2j) - i X(M - 1 - 2j)) and put it in bit-reversed place.
        for (j, (&(c, s), &to)) in self.pre.iter().zip(&self.order).enumerate() {
            let a = input.get(2 * j).copied().unwrap_or(0.0);
            let b = -input.get(m - 1 - 2 * j).copied().unwrap_or(0.0);
            let to = to as usize;
            if let (Some(re), Some(im)) = (work.re.get_mut(to), work.im.get_mut(to)) {
                *re = a * c - b * s;
                *im = a * s + b * c;
            }
        }
        self.fft.run(&mut work.re, &mut work.im);
        // Rotate again: the DCT-IV's even outputs v(2k) are the real parts, its odd ones
        // v(M - 1 - 2k) the imaginary parts. Each lands twice in the block (N = 2M, q = M/2):
        // y(n) = v(n + q) for n < q, -v(3q - 1 - n) for q <= n < 3q, -v(n - 3q) after. For k
        // below L/2 the even output is below q and the odd one at or above it; above, the other
        // way round.
        let q = m / 2;
        let (low, high) = output.split_at_mut((2 * q).min(output.len()));
        let (first, second) = low.split_at_mut(q.min(low.len()));
        let (third, fourth) = high.split_at_mut(q.min(high.len()));
        for (k, &(c, s)) in self.post.iter().enumerate() {
            let re = work.re.get(k).copied().unwrap_or(0.0);
            let im = work.im.get(k).copied().unwrap_or(0.0);
            let even = re * c - im * s;
            let odd = re * s + im * c;
            let (e, o) = (2 * k, m - 1 - 2 * k);
            if k < l / 2 {
                set(third, q - 1 - e, -even);
                set(fourth, e, -even);
                set(second, 2 * q - 1 - o, -odd);
                set(first, o - q, odd);
            } else {
                set(second, 2 * q - 1 - e, -even);
                set(first, e - q, even);
                set(third, q - 1 - o, -odd);
                set(fourth, o, -odd);
            }
        }
    }
}

/// Sets `out[i]` to `v`, if it's there.
#[inline]
fn set(out: &mut [f32], i: usize, v: f32) {
    if let Some(y) = out.get_mut(i) {
        *y = v;
    }
}

#[cfg(test)]
mod tests;
