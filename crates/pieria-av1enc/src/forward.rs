//! The forward transforms, which the specification leaves to the encoder: each the
//! least-squares inverse of the decoder's own inverse transform (`transform`).
//!
//! The DCT and ADST of AV1 are orthogonal, so the inverse transform's 1D basis vectors, measured
//! by running it on single coefficients, are orthogonal too, up to the rounding of their
//! integer arithmetic; a coefficient is then the residual's dot product with its basis vector
//! over the vector's squared length. The 2D inverse divides by `2^(rowShift + 4)` (7.13.3), so
//! the forward transform multiplies by it. Nothing here has to match a decoder bit for bit: the
//! encoder reconstructs from the coefficients it sends, with the decoder's inverse.

use crate::simd;
use crate::tables::{TRANSFORM_ROW_SHIFT, tx_type};
use crate::transform::{Row, inverse_1d};

mod quick;

pub(crate) use quick::{Differences, Made, Quick, Steps, turn};

/// How large the single coefficients are that the bases are measured with: large enough that
/// the inverse's rounding is lost in it.
const PROBE: i32 = 1 << 16;

/// Vectors the transforms work in, kept from one block to the next.
#[derive(Debug, Default)]
pub(crate) struct Room {
    wide: [Vec<f64>; 2],
    narrow: [Vec<f32>; 2],
    /// Levels turned about.
    turned: Vec<i32>,
}

impl Room {
    /// The levels of the last block [`Quick::levels_of`] made, turned about: the level of
    /// row `k`, column `x` at `x * rows + k`, for the rows it wrote.
    pub(crate) fn turned(&self) -> &[i32] {
        &self.turned
    }
}

/// The 1D forward bases of every size and kind.
#[derive(Debug, Clone)]
pub(crate) struct Forward {
    /// `[size][kind]` (size 0 to 3 for 4 to 32 points, kind 0 DCT and 1 ADST): `N × N`
    /// values, row `k` the analysis vector of coefficient `k`.
    bases: [[Vec<f64>; 2]; 4],
    /// The same, transposed: row `x` holds each vector's value at sample `x`.
    transposed: [[Vec<f64>; 2]; 4],
    /// The DCT worked out in fewer steps, for presets that take it.
    quick: Option<Quick>,
}

impl Forward {
    /// Measures the bases.
    pub(crate) fn new() -> Self {
        let mut bases: [[Vec<f64>; 2]; 4] = Default::default();
        for (size, row) in bases.iter_mut().enumerate() {
            let n = size as u32 + 2;
            for (adst, basis) in row.iter_mut().enumerate() {
                // There is no 32-point ADST; its slot stays a DCT and is never asked for.
                *basis = measure(n, adst == 1 && n <= 4);
            }
        }
        let transposed = bases.clone().map(|row| {
            row.map(|basis| {
                let n = basis.len().isqrt();
                (0..n * n)
                    .map(|i| basis.get((i % n) * n + i / n).copied().unwrap_or(0.0))
                    .collect()
            })
        });
        Self {
            bases,
            transposed,
            quick: None,
        }
    }

    /// The transforms with the DCT worked out in fewer steps too ([`quick`]), for whoever
    /// asks for it: its coefficients differ in their last bits from the others'.
    pub(crate) fn quick() -> Self {
        Self {
            quick: Some(Quick::new()),
            ..Self::new()
        }
    }

    /// The DCT in fewer steps, if these transforms have it.
    pub(crate) fn quicker(&self) -> Option<&Quick> {
        self.quick.as_ref()
    }

    /// The 2D forward transform of `residual` (by rows, `4 << tx` square) for transform type
    /// `kind`, into `out` the same way, in the units `Dequant` holds.
    #[cfg(test)]
    pub(crate) fn transform(&self, residual: &[i32], tx: usize, kind: u8, out: &mut [f64]) {
        self.transform_in(residual, tx, kind, out, &mut Default::default());
    }

    /// [`Forward::transform`], working in `room`: two vectors kept from one transform to the
    /// next, whatever they hold.
    pub(crate) fn transform_in(
        &self,
        residual: &[i32],
        tx: usize,
        kind: u8,
        out: &mut [f64],
        room: &mut Room,
    ) {
        let w = 4usize << tx;
        let column_adst = matches!(kind, tx_type::ADST_DCT | tx_type::ADST_ADST);
        let row_adst = matches!(kind, tx_type::DCT_ADST | tx_type::ADST_ADST);
        let rows = self
            .transposed
            .get(tx)
            .and_then(|r| r.get(usize::from(row_adst)));
        let (Some(rows), Some(columns)) = (rows, self.basis(tx, column_adst)) else {
            return;
        };
        let shift = TRANSFORM_ROW_SHIFT.get(tx).copied().unwrap_or(0) + 4;
        let scale = f64::from(1u32 << shift);
        // Rows first: tmp[y][j] = Σx residual[y][x] · rows[j][x], the sums in order of x.
        let [input, tmp] = &mut room.wide;
        input.clear();
        input.extend(residual.iter().map(|&r| f64::from(r)));
        // The first product writes all of `tmp` where the residual is the block's whole.
        if input.len() != w * w {
            tmp.clear();
        }
        tmp.resize(w * w, 0.0);
        simd::matmul(input, rows, w, tmp);
        // Then columns: out[i][j] = Σy columns[i][y] · tmp[y][j], in order of y.
        simd::matmul(columns, tmp, w, out);
        for o in out.iter_mut().take(w * w) {
            *o *= scale;
        }
    }

    fn basis(&self, tx: usize, adst: bool) -> Option<&[f64]> {
        self.bases
            .get(tx)?
            .get(usize::from(adst))
            .map(Vec::as_slice)
    }
}

/// The analysis vectors of the `1 << n`-point inverse DCT or ADST, by rows.
fn measure(n: u32, adst: bool) -> Vec<f64> {
    let size = 1usize << n;
    let mut synthesis = vec![0.0; size * size];
    for (k, vector) in synthesis.chunks_mut(size).enumerate() {
        let mut t: Row = [0; 32];
        if let Some(x) = t.get_mut(k) {
            *x = PROBE;
        }
        // At 40 bits nothing a single coefficient makes is out of range.
        inverse_1d(&mut t, n, adst, 40, &mut true);
        for (v, &s) in vector.iter_mut().zip(&t) {
            *v = f64::from(s) / f64::from(PROBE);
        }
    }
    for vector in synthesis.chunks_mut(size) {
        let length: f64 = vector.iter().map(|v| v * v).sum();
        vector.iter_mut().for_each(|v| *v /= length);
    }
    synthesis
}

#[cfg(test)]
mod tests;
