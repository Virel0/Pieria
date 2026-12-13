//! The forward DCT of an 8×8 block and its quantization (T.81 A.3.3, A.3.4), in floating point
//! as the definition gives it: the block's samples, shifted down by 128, through the cosine
//! basis along its rows and then its columns.

use std::sync::LazyLock;

/// `C(u) / 2 × cos((2x + 1)uπ / 16)` for each frequency `u` (rows) and sample `x` (columns),
/// with `C(0) = 1/√2` and `C(u) = 1` otherwise: one factor of A.3.3's `1/4 C(u) C(v)`.
pub(crate) static BASIS: LazyLock<[[f32; 8]; 8]> = LazyLock::new(|| {
    let mut basis = [[0.0; 8]; 8];
    for (u, row) in basis.iter_mut().enumerate() {
        let c = if u == 0 {
            std::f64::consts::FRAC_1_SQRT_2
        } else {
            1.0
        };
        for (x, v) in row.iter_mut().enumerate() {
            let angle = ((2 * x + 1) * u) as f64 * std::f64::consts::PI / 16.0;
            *v = (c / 2.0 * angle.cos()) as f32;
        }
    }
    basis
});

/// The DCT coefficients of `block` (samples row by row), quantized by `table` (row by row):
/// each coefficient divided by its step and rounded to the nearest whole number (A.3.4), row
/// by row.
pub(crate) fn quantized(block: &[u8; 64], table: &[u8; 64]) -> [i16; 64] {
    let basis = &*BASIS;
    let shifted: [f32; 64] = block.map(|s| f32::from(s) - 128.0);
    // Along the rows, each result stored down a column: columns[u][y] = Σx basis[u][x] · s[y][x].
    let mut columns = [[0.0_f32; 8]; 8];
    for (y, samples) in shifted.as_chunks::<8>().0.iter().enumerate() {
        for (column, b) in columns.iter_mut().zip(basis) {
            let sum = b.iter().zip(samples).map(|(c, s)| c * s).sum();
            if let Some(at) = column.get_mut(y) {
                *at = sum;
            }
        }
    }
    // Down the columns: S[v][u] = Σy basis[v][y] · columns[u][y], then quantized.
    let mut out = [0_i16; 64];
    let steps = table.as_chunks::<8>().0;
    for ((line, b), steps) in out.as_chunks_mut::<8>().0.iter_mut().zip(basis).zip(steps) {
        for ((o, column), &q) in line.iter_mut().zip(&columns).zip(steps) {
            let s: f32 = b.iter().zip(column).map(|(c, r)| c * r).sum();
            *o = (s / f32::from(q.max(1))).round() as i16;
        }
    }
    out
}

#[cfg(test)]
mod tests;
