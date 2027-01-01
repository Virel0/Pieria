//! The two things a check asks of a Fourier transform: how much of a passage's power lies at each
//! frequency, and how far apart two passages that may be the same lie in time.

use pieria_vorbis::Fft;

/// A transform of one size.
pub(crate) struct Transform {
    fft: Fft,
    points: usize,
}

/// A transformed passage, real parts and imaginary ones.
pub(crate) type Bins = (Vec<f32>, Vec<f32>);

impl Transform {
    /// Of `points`, a power of two from 16 up.
    pub(crate) fn new(points: usize) -> Self {
        Self {
            fft: Fft::new(points),
            points,
        }
    }

    /// Transforms the complex values that `at` gives by their place, in the direction
    /// e^(+2πi nk/N).
    fn run(&self, at: impl Fn(usize) -> (f32, f32)) -> Bins {
        let bits = self.points.trailing_zeros();
        let (mut re, mut im): Bins = (0..self.points)
            .map(|i| at(i.reverse_bits() >> (usize::BITS - bits)))
            .unzip();
        self.fft.run(&mut re, &mut im);
        (re, im)
    }

    /// Transforms `samples`, with zeros after them.
    pub(crate) fn real(&self, samples: &[f32]) -> Bins {
        self.run(|i| (samples.get(i).copied().unwrap_or(0.0), 0.0))
    }

    /// Adds to `power` what two real passages hold together at each frequency up to half the
    /// sample rate, `window` applied to each.
    pub(crate) fn add_power(&self, pair: [&[f32]; 2], window: &[f32], power: &mut [f64]) {
        let [a, b] = pair;
        let value = |from: &[f32], i: usize| {
            from.get(i).copied().unwrap_or(0.0) * window.get(i).copied().unwrap_or(0.0)
        };
        let (re, im) = self.run(|i| (value(a, i), value(b, i)));
        let bin = |k: usize| {
            let k = k % self.points;
            let part = |v: &[f32]| f64::from(v.get(k).copied().unwrap_or(0.0));
            part(&re).powi(2) + part(&im).powi(2)
        };
        // The two share the transform: |A|² + |B|² is the mean of the two bins that mirror.
        for (k, p) in power.iter_mut().enumerate() {
            *p += (bin(k) + bin(self.points - k)) / 2.0;
        }
    }

    /// How well `b` fits `a` when moved later by each of `-most..=most` samples: the sum of their
    /// products, not scaled. Both are [`real`](Self::real) transforms of at most the points less
    /// `most` samples.
    pub(crate) fn correlate(&self, a: &Bins, b: &Bins, most: usize) -> Vec<f32> {
        let get = |v: &[f32], i: usize| v.get(i).copied().unwrap_or(0.0);
        let scale = 1.0 / self.points as f32;
        // conj(A)·B, whose transform in this direction at n is the sum of a(t)·b(t − n): with the
        // forward transform taken in this direction too, n counts how much later a is than b.
        let (fit, _) = self.run(|k| {
            let (ar, ai) = (get(&a.0, k), get(&a.1, k));
            let (br, bi) = (get(&b.0, k), get(&b.1, k));
            ((ar * br + ai * bi) * scale, (ar * bi - ai * br) * scale)
        });
        (0..=2 * most)
            .map(|i| get(&fit, (self.points + i - most) % self.points))
            .collect()
    }
}

#[cfg(test)]
mod tests;
