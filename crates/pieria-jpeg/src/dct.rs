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

/// The 8-point DCT of `line` with the [`BASIS`]: since `basis[u][7 − x]` is `basis[u][x]`
/// for even `u` and its negative for odd `u`, each even coefficient takes the sums
/// `s[x] + s[7 − x]` and each odd one the differences, half the products of the plain sum.
fn forward(line: &[f32; 8]) -> [f32; 8] {
    let basis = &*BASIS;
    let mut sums = [0.0_f32; 4];
    let mut differences = [0.0_f32; 4];
    for (x, (sum, difference)) in sums.iter_mut().zip(&mut differences).enumerate() {
        let (a, b) = (
            line.get(x).copied().unwrap_or(0.0),
            line.get(7 - x).copied().unwrap_or(0.0),
        );
        (*sum, *difference) = (a + b, a - b);
    }
    let mut out = [0.0_f32; 8];
    for (u, (o, b)) in out.iter_mut().zip(basis).enumerate() {
        let half = if u % 2 == 0 { &sums } else { &differences };
        *o = b.iter().zip(half).map(|(c, s)| c * s).sum();
    }
    out
}

/// The DCT coefficients of `block` (samples row by row), quantized by `table` (row by row):
/// each coefficient divided by its step and rounded to the nearest whole number (A.3.4), row
/// by row. A flat block, all its samples alike, has only its DC coefficient, `8 (s − 128)`.
pub(crate) fn quantized(block: &[u8; 64], table: &[u8; 64]) -> [i16; 64] {
    let mut out = [0_i16; 64];
    let step = |k: usize| f32::from(table.get(k).copied().unwrap_or(1).max(1));
    if block.iter().all(|&s| s == block[0]) {
        out[0] = (8.0 * (f32::from(block[0]) - 128.0) / step(0)).round() as i16;
        return out;
    }
    let shifted: [f32; 64] = block.map(|s| f32::from(s) - 128.0);
    // Along the rows, each result stored down a column: columns[u][y].
    let mut columns = [[0.0_f32; 8]; 8];
    for (y, samples) in shifted.as_chunks::<8>().0.iter().enumerate() {
        for (column, value) in columns.iter_mut().zip(forward(samples)) {
            if let Some(at) = column.get_mut(y) {
                *at = value;
            }
        }
    }
    // Down the columns, then quantized: out[v][u] from columns[u].
    for (u, column) in columns.iter().enumerate() {
        for (v, value) in forward(column).iter().enumerate() {
            if let Some(o) = out.get_mut(v * 8 + u) {
                *o = (value / step(v * 8 + u)).round() as i16;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests;
