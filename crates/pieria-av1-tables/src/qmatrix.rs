//! The quantizer matrices of every transform size, derived from the fundamental ones as the
//! specification describes (9.5.2).

use crate::qmatrix0::{QM_SQUARE_0, QM_WIDE_0};
use crate::qmatrix1::{QM_SQUARE_1, QM_WIDE_1};
use crate::qmatrix2::{QM_SQUARE_2, QM_WIDE_2};
use crate::qmatrix3::{QM_SQUARE_3, QM_WIDE_3};
use crate::qmatrix4::{QM_SQUARE_4, QM_WIDE_4};
use crate::{QM_OFFSET, TX_HEIGHT, TX_WIDTH};

/// `QM_TOTAL_SIZE`: the entries a level's matrices of one plane type take.
pub const QM_TOTAL_SIZE: usize = 3344;

/// The sets of matrices in each part of the tables: a level's luma or chroma matrices.
const SETS_PER_PART: usize = 6;
/// The entries on and below the diagonal of a 32x32 matrix.
const TRIANGLE: usize = 528;

/// The entry at row `i`, column `j` of the symmetric 32x32 matrix `triangle` holds.
fn square(triangle: &[u8], i: usize, j: usize) -> u8 {
    let (row, col) = (i.max(j), i.min(j));
    triangle
        .get(row * (row + 1) / 2 + col)
        .copied()
        .unwrap_or(0)
}

/// The entry at row `i`, column `j` of the matrix of a transform `w` across and `h` down.
fn entry(triangle: &[u8], wide: &[u8], w: usize, h: usize, i: usize, j: usize) -> u8 {
    let (fw, fh) = match w.cmp(&h) {
        std::cmp::Ordering::Equal => (32, 32),
        std::cmp::Ordering::Greater => (32, 16),
        std::cmp::Ordering::Less => (16, 32),
    };
    let (rw, rh) = (fw / w, fh / h);
    let (y, x) = (rh * i + rh.div_ceil(2) - 1, rw * j + rw.div_ceil(2) - 1);
    match w.cmp(&h) {
        std::cmp::Ordering::Equal => square(triangle, y, x),
        std::cmp::Ordering::Greater => wide.get(y * 32 + x).copied().unwrap_or(0),
        // A 16x32 matrix is its 32x16 one turned over its diagonal.
        std::cmp::Ordering::Less => wide.get(x * 32 + y).copied().unwrap_or(0),
    }
}

/// `Quantizer_Matrix[ 15 ][ 2 ][ QM_TOTAL_SIZE ]`, its entries one after another: for each
/// level and plane type (luma, then chroma), the matrix of each transform size at
/// [`QM_OFFSET`](crate::QM_OFFSET), a row after another.
pub fn quantizer_matrices() -> Vec<u8> {
    let parts: [(&[u8], &[u8]); 5] = [
        (&QM_SQUARE_0, &QM_WIDE_0),
        (&QM_SQUARE_1, &QM_WIDE_1),
        (&QM_SQUARE_2, &QM_WIDE_2),
        (&QM_SQUARE_3, &QM_WIDE_3),
        (&QM_SQUARE_4, &QM_WIDE_4),
    ];
    let mut all = vec![0u8; 30 * QM_TOTAL_SIZE];
    let sets = parts.iter().flat_map(|(squares, wides)| {
        let (squares, wides) = (
            squares.as_chunks::<TRIANGLE>().0,
            wides.as_chunks::<512>().0,
        );
        squares.iter().zip(wides).take(SETS_PER_PART)
    });
    for ((triangle, wide), out) in sets.zip(all.as_chunks_mut::<QM_TOTAL_SIZE>().0) {
        let sizes = QM_OFFSET.iter().zip(TX_WIDTH.iter().zip(&TX_HEIGHT));
        for (&at, (&w, &h)) in sizes {
            let (w, h) = (usize::from(w).min(32), usize::from(h).min(32));
            let Some(matrix) = out.get_mut(usize::from(at)..usize::from(at) + w * h) else {
                continue;
            };
            for (i, row) in matrix.chunks_exact_mut(w).enumerate() {
                for (j, v) in row.iter_mut().enumerate() {
                    *v = entry(triangle, wide, w, h, i, j);
                }
            }
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    /// CRC-32 (the one zlib computes), bit by bit.
    fn crc32(data: &[u8]) -> u32 {
        let mut crc = !0u32;
        for &byte in data {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xEDB8_8320 & 0u32.wrapping_sub(crc & 1));
            }
        }
        !crc
    }

    #[test]
    fn the_derived_matrices_are_the_specifications() {
        // `extract.py` prints this CRC-32 of the specification's whole table.
        let all = quantizer_matrices();
        assert_eq!(all.len(), 15 * 2 * QM_TOTAL_SIZE);
        assert_eq!(crc32(&all), 0xd239_36b0);
        // The first luma matrix opens with its 4x4 size.
        assert_eq!(&all[..8], &[32, 43, 73, 97, 43, 67, 94, 110]);
    }

    #[test]
    fn scans_cover_their_blocks() {
        for scan in [
            &crate::DEFAULT_SCAN_4X4[..],
            &crate::MROW_SCAN_16X16,
            &crate::DEFAULT_SCAN_32X32,
        ] {
            let mut seen = vec![false; scan.len()];
            scan.iter().for_each(|&at| seen[usize::from(at)] = true);
            assert!(seen.iter().all(|&s| s));
        }
    }
}
