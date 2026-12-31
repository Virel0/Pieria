//! The inverse transforms of annex A: 8 × 8, 8 × 4, 4 × 8 and 4 × 4, exactly as its matrices
//! give them. Rows are transformed first, `(D · T + 4) >> 3`, then columns,
//! `(T' · E + C + 64) >> 7`, where `C` adds one to the lower four rows of an eight-row block.

/// The 8-point transform of `d`, before rounding: `d · T8` (figure 157).
#[inline(always)]
fn eight(d: [i32; 8]) -> [i32; 8] {
    let a = 12 * (d[0] + d[4]);
    let b = 12 * (d[0] - d[4]);
    let c = 16 * d[2] + 6 * d[6];
    let e = 6 * d[2] - 16 * d[6];
    let even = [a + c, b + e, b - e, a - c];
    let odd = [
        16 * d[1] + 15 * d[3] + 9 * d[5] + 4 * d[7],
        15 * d[1] - 4 * d[3] - 16 * d[5] - 9 * d[7],
        9 * d[1] - 16 * d[3] + 4 * d[5] + 15 * d[7],
        4 * d[1] - 9 * d[3] + 15 * d[5] - 16 * d[7],
    ];
    [
        even[0] + odd[0],
        even[1] + odd[1],
        even[2] + odd[2],
        even[3] + odd[3],
        even[3] - odd[3],
        even[2] - odd[2],
        even[1] - odd[1],
        even[0] - odd[0],
    ]
}

/// The 4-point transform of `d`, before rounding: `d · T4` (figure 158).
#[inline(always)]
fn four(d: [i32; 4]) -> [i32; 4] {
    let a = 17 * (d[0] + d[2]);
    let b = 17 * (d[0] - d[2]);
    let c = 22 * d[1] + 10 * d[3];
    let e = 10 * d[1] - 22 * d[3];
    [a + c, b + e, b - e, a - c]
}

/// A block of coefficients or of the samples they give, eight to a row; a narrower or lower
/// transform uses the top left of it.
pub(crate) type Block = [i16; 64];

/// Transforms the rows of the `width` by `height` block at (`x`, `y`) of `block`.
#[inline(always)]
fn rows(block: &mut Block, x: usize, y: usize, width: usize, height: usize) {
    for row in block.as_chunks_mut::<8>().0.iter_mut().skip(y).take(height) {
        if width == 8 {
            let out = eight(row.map(i32::from));
            for (o, v) in row.iter_mut().zip(out) {
                *o = ((v + 4) >> 3) as i16;
            }
        } else if let Some(part) = row.get_mut(x..x + 4).and_then(|p| p.first_chunk_mut::<4>()) {
            let out = four(part.map(i32::from));
            for (o, v) in part.iter_mut().zip(out) {
                *o = ((v + 4) >> 3) as i16;
            }
        }
    }
}

/// Transforms the columns of the `width` by `height` block at (`x`, `y`) of `block`.
#[inline(always)]
fn columns(block: &mut Block, x: usize, y: usize, width: usize, height: usize) {
    for col in x..x + width {
        if height == 8 {
            let mut d = [0i32; 8];
            for (v, row) in d.iter_mut().zip(block.as_chunks::<8>().0) {
                *v = row.get(col).copied().map_or(0, i32::from);
            }
            let out = eight(d);
            for (i, (row, v)) in block.as_chunks_mut::<8>().0.iter_mut().zip(out).enumerate() {
                if let Some(o) = row.get_mut(col) {
                    *o = ((v + 64 + i32::from(i >= 4)) >> 7) as i16;
                }
            }
        } else {
            let mut d = [0i32; 4];
            for (v, row) in d.iter_mut().zip(block.as_chunks::<8>().0.iter().skip(y)) {
                *v = row.get(col).copied().map_or(0, i32::from);
            }
            let out = four(d);
            let rows = block.as_chunks_mut::<8>().0.iter_mut().skip(y);
            for (row, v) in rows.zip(out) {
                if let Some(o) = row.get_mut(col) {
                    *o = ((v + 64) >> 7) as i16;
                }
            }
        }
    }
}

/// The inverse transform of the `width` by `height` (each 4 or 8) coefficients at (`x`, `y`)
/// of `block`, in place.
#[inline]
pub(crate) fn inverse(block: &mut Block, x: usize, y: usize, width: usize, height: usize) {
    rows(block, x, y, width, height);
    columns(block, x, y, width, height);
}

/// The inverse 8 × 8 transform of `block`, in place.
#[cfg(test)]
pub(crate) fn inverse_8x8(block: &mut Block) {
    inverse(block, 0, 0, 8, 8);
}

#[cfg(test)]
mod tests {
    use super::*;

    const T8: [[i32; 8]; 8] = [
        [12, 12, 12, 12, 12, 12, 12, 12],
        [16, 15, 9, 4, -4, -9, -15, -16],
        [16, 6, -6, -16, -16, -6, 6, 16],
        [15, -4, -16, -9, 9, 16, 4, -15],
        [12, -12, -12, 12, 12, -12, -12, 12],
        [9, -16, 4, 15, -15, -4, 16, -9],
        [6, -16, 16, -6, -6, 16, -16, 6],
        [4, -9, 15, -16, 16, -15, 9, -4],
    ];
    const T4: [[i32; 4]; 4] = [
        [17, 17, 17, 17],
        [22, 10, -10, -22],
        [17, -17, -17, 17],
        [10, -22, 22, -10],
    ];

    /// Annex A's formula, written out as its matrix products.
    fn reference(block: &Block, x: usize, y: usize, w: usize, h: usize) -> Block {
        let t = |n: usize, k: usize, j: usize| if n == 8 { T8[k][j] } else { T4[k][j] };
        let mut e = [[0i32; 8]; 8];
        for (i, row) in e.iter_mut().enumerate().take(h) {
            for (j, v) in row.iter_mut().enumerate().take(w) {
                let sum: i32 = (0..w)
                    .map(|k| i32::from(block[(y + i) * 8 + x + k]) * t(w, k, j))
                    .sum();
                *v = (sum + 4) >> 3;
            }
        }
        let mut out = *block;
        for i in 0..h {
            for j in 0..w {
                let sum: i32 = (0..h).map(|k| t(h, k, i) * e[k][j]).sum();
                let c = i32::from(h == 8 && i >= 4);
                out[(y + i) * 8 + x + j] = ((sum + c + 64) >> 7) as i16;
            }
        }
        out
    }

    #[test]
    fn every_size_matches_the_matrices() {
        let mut seed = 0x2545_F491u32;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        for round in 0..400 {
            let mut block = [0i16; 64];
            for v in &mut block {
                // Sparse blocks and dense ones, within the 12-bit range the standard keeps.
                if round % 3 != 0 || next() % 5 == 0 {
                    *v = (next() % 1200) as i16 - 600;
                }
            }
            for (x, y, w, h) in [
                (0, 0, 8, 8),
                (0, 0, 8, 4),
                (0, 4, 8, 4),
                (0, 0, 4, 8),
                (4, 0, 4, 8),
                (0, 0, 4, 4),
                (4, 0, 4, 4),
                (0, 4, 4, 4),
                (4, 4, 4, 4),
            ] {
                let mut got = block;
                inverse(&mut got, x, y, w, h);
                assert_eq!(got, reference(&block, x, y, w, h), "{w} by {h} at {x}, {y}");
            }
        }
    }

    #[test]
    fn a_lone_dc_fills_the_block() {
        let mut block = [0i16; 64];
        block[0] = 64;
        inverse_8x8(&mut block);
        // (64 · 12 + 4) >> 3 = 96, then (96 · 12 + 64) >> 7 = 9, and one more below.
        assert!(block[..32].iter().all(|&v| v == 9));
        assert!(block[32..].iter().all(|&v| v == 9));
    }
}
