//! The forward DCT in few steps, and a block's levels straight from its samples, for
//! [`crate::Preset::LIVE`].
//!
//! A DCT of `n` samples splits in two of half the size: one of the sums of each sample and
//! its mirror, which gives the even coefficients, and one of their differences, each times
//! twice the cosine of its place, whose coefficient `k` is the sum of the odd coefficients
//! `2k - 1` and `2k + 1`. Halving down to one sample, 32 samples take 81 products and 240
//! additions where the whole matrix takes 1024 of each. A block's columns go through side
//! by side, a row of them at each step, in `f32`: every step is one addition or one product
//! for each column, in the same order on any processor, so the coefficients, and the levels
//! made of them, are the same everywhere. The coefficients are what [`super::Forward`] gives
//! but for their last bits, which is all 24 bits of mantissa leave of sums under 2^21.
//!
//! The levels come from the coefficients in the same pass, by the rule of
//! `crate::quant` in `f32`: a coefficient over its step, a part of a step added, rounded
//! down; a level of ±1 not worth its bits left out; and the end of the block from each
//! level's place in the scan.

mod levels;

pub(crate) use levels::{Differences, Steps};

/// The cosines of every size's differences, and what brings a coefficient to the scale of
/// [`super::Forward`]'s.
#[derive(Debug, Clone)]
pub(crate) struct Quick {
    /// For each `n` of 2, 4, 8, 16 and 32: `2 cos(π (2i + 1) / 2n)` for `i` below `n / 2`.
    twice: [Vec<f32>; 5],
    /// For each size of 4, 8, 16 and 32: each coefficient's share of the scale, whose
    /// product over its row and column is the whole.
    scale: [Vec<f32>; 4],
    /// For each size, one more than each coefficient's place in the scan, the block turned
    /// about (column `j` of row `i` at `j * n + i`); 0 for the first coefficient.
    places: [Vec<i32>; 4],
}

impl Quick {
    pub(super) fn new() -> Self {
        let twice = std::array::from_fn(|level| {
            let n = 2usize << level;
            let cosine = |i: usize| {
                let angle = std::f64::consts::PI * (2 * i + 1) as f64 / (2 * n) as f64;
                (2.0 * angle.cos()) as f32
            };
            (0..n / 2).map(cosine).collect()
        });
        // An orthonormal DCT's coefficients, times 8 over the two dimensions, or 4 at 32.
        let scale = std::array::from_fn(|tx| {
            let n = 4usize << tx;
            let whole: f64 = if tx >= 3 { 2.0 } else { 8f64.sqrt() };
            let of = |k: usize| whole * (if k == 0 { 1.0 } else { 2.0 } / n as f64).sqrt();
            (0..n).map(|k| of(k) as f32).collect()
        });
        let places = std::array::from_fn(|tx| {
            let n = 4usize << tx;
            let mut places = vec![0; n * n];
            for (at, &p) in crate::tables::scan(tx).iter().enumerate().skip(1) {
                let p = usize::from(p);
                if let Some(place) = places.get_mut((p % n) * n + p / n) {
                    *place = at as i32 + 1;
                }
            }
            places
        });
        Self {
            twice,
            scale,
            places,
        }
    }

    /// The DCT along the first axis of `x`, whose rows hold a value for each column, in
    /// place and without its scale; `spare` is as long and left with what the steps made.
    fn columns<const N: usize>(&self, x: &mut [[f32; N]], spare: &mut [[f32; N]]) {
        let half = x.len() / 2;
        if half == 0 || spare.len() != x.len() {
            return;
        }
        if let [a, b, c, d] = x {
            return self.four([a, b, c, d]);
        }
        let twice = self.twice.get(half.ilog2() as usize);
        let twice = twice.map_or(&[][..], Vec::as_slice);
        let (sums, differences) = spare.split_at_mut(half);
        let (low, high) = x.split_at_mut(half);
        let pairs = low.iter().zip(high.iter().rev());
        for (((a, b), &c), (s, d)) in pairs.zip(twice).zip(sums.iter_mut().zip(&mut *differences)) {
            for (((s, d), &a), &b) in s.iter_mut().zip(d).zip(a).zip(b) {
                (*s, *d) = (a + b, (a - b) * c);
            }
        }
        self.columns(sums, low);
        self.columns(differences, high);
        // Coefficient 1 is its own mirror at -1, so half the first sum; each later odd one
        // is its sum less the odd one before.
        let mut before = [0f32; N];
        let halves = sums.iter().zip(&*differences);
        let pairs = x.as_chunks_mut::<2>().0.iter_mut();
        for (k, ([into_even, into_odd], (even, odd))) in pairs.zip(halves).enumerate() {
            *into_even = *even;
            for ((o, &d), b) in into_odd.iter_mut().zip(odd).zip(&mut before) {
                *o = if k == 0 { d * 0.5 } else { d - *b };
                *b = *o;
            }
        }
    }

    /// [`Quick::columns`] of four rows, its steps written out: the same sums and products
    /// in the same order, without a step that calls the next.
    #[inline(always)]
    fn four<const N: usize>(&self, [x0, x1, x2, x3]: [&mut [f32; N]; 4]) {
        let [Some(&[c2]), Some(&[c40, c41])] = [0, 1].map(|n| self.twice.get(n).map(Vec::as_slice))
        else {
            return;
        };
        let lanes = x0.iter_mut().zip(x1).zip(x2.iter_mut().zip(x3));
        for ((x0, x1), (x2, x3)) in lanes {
            let (s0, d0) = (*x0 + *x3, (*x0 - *x3) * c40);
            let (s1, d1) = (*x1 + *x2, (*x1 - *x2) * c41);
            let (even, odd) = (s0 + s1, (s0 - s1) * c2 * 0.5);
            let (sum, rest) = (d0 + d1, (d0 - d1) * c2 * 0.5);
            let first = sum * 0.5;
            (*x0, *x1, *x2, *x3) = (even, first, odd, rest - first);
        }
    }

    /// The coefficients of `residual`, a block `4 << tx` wide, into `out`, as
    /// [`super::Forward::transform`] gives them for the DCT both ways.
    #[cfg(test)]
    pub(super) fn transform(&self, residual: &[i32], tx: usize, out: &mut [f64]) {
        fn of<const N: usize>(quick: &Quick, residual: &[i32], tx: usize, out: &mut [f64]) {
            let mut x = vec![[0f32; N]; N];
            let mut spare = x.clone();
            for (row, from) in x.iter_mut().zip(residual.chunks(N)) {
                for (v, &r) in row.iter_mut().zip(from) {
                    *v = r as f32;
                }
            }
            quick.columns(&mut x, &mut spare);
            turn(&x, &mut spare);
            quick.columns(&mut spare, &mut x);
            let scale = &quick.scale[tx];
            for (i, line) in out.chunks_mut(N).take(N).enumerate() {
                for (j, o) in line.iter_mut().enumerate() {
                    *o = f64::from(spare[j][i] * scale[i] * scale[j]);
                }
            }
        }
        match tx {
            0 => of::<4>(self, residual, tx, out),
            1 => of::<8>(self, residual, tx, out),
            2 => of::<16>(self, residual, tx, out),
            _ => of::<32>(self, residual, tx, out),
        }
    }
}

/// `into[j][i] = from[i][j]` for as many rows of `from` as `into` is wide and as many of
/// `into` as `from` is wide: a block turned about its diagonal, four rows and columns at a
/// time, which the compiler makes of four registers shuffled. Both widths are multiples of 4.
pub(crate) fn turn<T: Copy, const N: usize, const W: usize>(from: &[[T; N]], into: &mut [[T; W]]) {
    let (bands, _) = into.as_chunks_mut::<4>();
    for (i, rows) in from.as_chunks::<4>().0.iter().enumerate().take(W / 4) {
        let [a, b, c, d] = rows.each_ref().map(|row| row.as_chunks::<4>().0);
        let tiles = a.iter().zip(b).zip(c.iter().zip(d));
        for (((a, b), (c, d)), band) in tiles.zip(bands.iter_mut()) {
            for (k, row) in band.iter_mut().enumerate() {
                let tile = row.as_chunks_mut::<4>().0.get_mut(i);
                let (Some(tile), Some(lanes)) = (tile, lanes(a, b, c, d, k)) else {
                    return;
                };
                *tile = lanes;
            }
        }
    }
}

/// Value `k` of each of four rows of four.
#[inline(always)]
fn lanes<T: Copy>(a: &[T; 4], b: &[T; 4], c: &[T; 4], d: &[T; 4], k: usize) -> Option<[T; 4]> {
    Some([*a.get(k)?, *b.get(k)?, *c.get(k)?, *d.get(k)?])
}

#[cfg(test)]
mod tests {
    use super::super::Forward;

    #[test]
    fn the_quick_dct_gives_the_coefficients_of_the_whole_matrix() {
        let (slow, quick) = (Forward::new(), Forward::quick());
        let quick = quick.quick.as_ref().unwrap();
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
                quick.transform(&residual, tx, &mut b);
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
