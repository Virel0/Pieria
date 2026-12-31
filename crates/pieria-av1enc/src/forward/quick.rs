//! The forward DCT in fewer steps than a product with its whole matrix. A DCT of `n` samples
//! splits in two: the sums of each sample and its mirror go through a DCT of half the size
//! for the even coefficients, and the differences give the odd ones as `n / 2` products
//! each. Halving down to one sample, 32 samples take 341 products for the 1024 of the
//! matrix. A block's columns go through side by side, a row of them at each step, in `f32`:
//! every step is one addition or one product and addition for each column, in the same
//! order on any processor, so the coefficients are the same everywhere. They are what
//! [`super::Forward`] gives but for their last bits, which is all 24 bits of mantissa leave
//! of sums under 2^21.

use super::Room;

/// The cosines of every size's odd coefficients, and what brings a coefficient to the
/// scale of [`super::Forward`]'s.
#[derive(Debug, Clone)]
pub(super) struct Quick {
    /// For each `n` of 2, 4, 8, 16 and 32: `cos(π (2i + 1)(2k + 1) / 2n)` by `k` then `i`,
    /// each below `n / 2`.
    odd: [Vec<f32>; 5],
    /// For each size of 4, 8, 16 and 32: each coefficient's share of the scale, whose
    /// product over its row and column is the whole.
    scale: [Vec<f32>; 4],
}

impl Quick {
    pub(super) fn new() -> Self {
        let odd = std::array::from_fn(|level| {
            let n = 2usize << level;
            let cosine = |k: usize, i: usize| {
                let angle = std::f64::consts::PI * ((2 * i + 1) * (2 * k + 1)) as f64;
                (angle / (2 * n) as f64).cos() as f32
            };
            (0..n / 2)
                .flat_map(|k| (0..n / 2).map(move |i| cosine(k, i)))
                .collect()
        });
        // An orthonormal DCT's coefficients, times 8 over the two dimensions, or 4 at 32.
        let scale = std::array::from_fn(|tx| {
            let n = 4usize << tx;
            let whole: f64 = if tx >= 3 { 2.0 } else { 8f64.sqrt() };
            let of = |k: usize| whole * (if k == 0 { 1.0 } else { 2.0 } / n as f64).sqrt();
            (0..n).map(|k| of(k) as f32).collect()
        });
        Self { odd, scale }
    }

    /// The DCT along the first axis of `x`, `n` rows of `w` columns, into `out` likewise,
    /// without its scale; `x` and `spare` are left with what the steps made.
    fn columns(
        &self,
        x: &mut Vec<f32>,
        spare: &mut Vec<f32>,
        out: &mut [f32],
        (n, w): (usize, usize),
    ) {
        spare.clear();
        spare.resize(n * w, 0.0);
        let (mut size, mut stride) = (n, 1);
        while size > 1 {
            let half = size / 2;
            let cosines = self
                .odd
                .get(size.ilog2() as usize - 1)
                .map_or(&[][..], Vec::as_slice);
            let (sums, differences) = spare.split_at_mut(half * w);
            for i in 0..half {
                let a = x.get(i * w..(i + 1) * w).unwrap_or(&[]);
                let b = x.get((size - 1 - i) * w..(size - i) * w).unwrap_or(&[]);
                let s = sums.get_mut(i * w..(i + 1) * w).unwrap_or(&mut []);
                let d = differences.get_mut(i * w..(i + 1) * w).unwrap_or(&mut []);
                for (((s, d), &a), &b) in s.iter_mut().zip(d).zip(a).zip(b) {
                    (*s, *d) = (a + b, a - b);
                }
            }
            for k in 0..half {
                let at = (2 * k + 1) * stride * w;
                let into = out.get_mut(at..at + w).unwrap_or(&mut []);
                into.fill(0.0);
                for i in 0..half {
                    let c = cosines.get(k * half + i).copied().unwrap_or(0.0);
                    let d = differences.get(i * w..(i + 1) * w).unwrap_or(&[]);
                    for (o, &d) in into.iter_mut().zip(d) {
                        *o += d * c;
                    }
                }
            }
            std::mem::swap(x, spare);
            (size, stride) = (half, stride * 2);
        }
        if let (Some(into), Some(from)) = (out.get_mut(..w), x.get(..w)) {
            into.copy_from_slice(from);
        }
    }

    /// The coefficients of `residual`, a block `4 << tx` wide, into `out`, as
    /// [`super::Forward::transform_in`] gives them for the DCT both ways.
    pub(super) fn transform(&self, residual: &[i32], tx: usize, out: &mut [f64], room: &mut Room) {
        let n = 4usize << tx;
        let [x, spare, half] = &mut room.narrow;
        x.clear();
        x.extend(residual.iter().take(n * n).map(|&r| r as f32));
        x.resize(n * n, 0.0);
        half.clear();
        half.resize(n * n, 0.0);
        self.columns(x, spare, half, (n, n));
        // The rows next: turned about, they are columns.
        x.clear();
        x.extend((0..n * n).map(|i| half.get((i % n) * n + i / n).copied().unwrap_or(0.0)));
        self.columns(x, spare, half, (n, n));
        let scale = self.scale.get(tx).map_or(&[][..], Vec::as_slice);
        for (i, line) in out.chunks_mut(n).take(n).enumerate() {
            let down = scale.get(i).copied().unwrap_or(0.0);
            for (j, (o, &across)) in line.iter_mut().zip(scale).enumerate() {
                let v = half.get(j * n + i).copied().unwrap_or(0.0);
                *o = f64::from(v * down * across);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::Forward;

    #[test]
    fn the_quick_dct_gives_the_coefficients_of_the_whole_matrix() {
        let (slow, quick) = (Forward::new(), Forward::quick());
        let mut state = 12345u32;
        for tx in 0..4 {
            let n = 4usize << tx;
            for _ in 0..4 {
                let residual: Vec<i32> = (0..n * n)
                    .map(|_| {
                        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                        (state >> 21) as i32 - 1023
                    })
                    .collect();
                let (mut a, mut b) = (vec![0.0; n * n], vec![0.0; n * n]);
                slow.transform(&residual, tx, 0, &mut a);
                quick.transform(&residual, tx, 0, &mut b);
                // The matrix inverts the decoder's own transform, whose 12-bit cosines put its
                // coefficients a few parts in ten thousand of the largest from the DCT's.
                let most = a.iter().fold(0f64, |m, x| m.max(x.abs()));
                for (x, y) in a.iter().zip(&b) {
                    assert!((x - y).abs() < 0.5 + most / 1000.0, "{tx}: {x} against {y}");
                }
            }
        }
    }
}
