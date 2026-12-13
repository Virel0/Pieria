//! The vector code beside its scalar twin, for the `h264_simd` fuzz target to compare (see
//! `docs/decisions/simd.md`). Not part of the crate's interface.

use crate::simd;

/// 16 rows of 8 samples.
pub type Rows = [[u8; 8]; 16];

/// 8 lanes of 16 samples.
pub type Lanes = [[u8; 16]; 8];

/// 16 rows of 8 samples turned into 8 lanes of 16, by the vector units where the processor
/// has them and by the twin, and the vector units' lanes turned back by each.
pub fn transposes(rows: &Rows) -> (Lanes, Lanes, [Rows; 2]) {
    let lanes = simd::rows_to_lanes(rows);
    let back = [
        simd::lanes_to_rows(&lanes),
        simd::lanes_to_rows_twin(&lanes),
    ];
    (lanes, simd::rows_to_lanes_twin(rows), back)
}

/// The 4x4 inverse transform of `d` added to `px`, by the vector units where the processor has
/// them and by the twin. `d` holds scaled coefficients, which fit 16 bits.
pub fn idct4_add(d: &[i32; 16], px: &[[u8; 4]; 4]) -> ([[u8; 4]; 4], [[u8; 4]; 4]) {
    (simd::idct4_add(d, px), simd::idct4_add_twin(d, px))
}
