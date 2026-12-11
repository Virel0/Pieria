//! Writing a macroblock's blocks for a test stream: DC coefficients only, chosen so the inverse
//! DCT's samples are whole numbers plus at most 0.25 from mismatch control's (7, 7), which every
//! conforming inverse DCT rounds the same way.

use super::{Slice, Stream, code_of};
use crate::tables::{self, INTRA, MbType, PATTERN};

/// Writes an intra DC differential of `diff` from Table B.12 or B.13 (7.2.1).
fn dc(st: &mut Stream, luma: bool, diff: i32) {
    let size = 32 - diff.unsigned_abs().leading_zeros();
    let table = if luma {
        &tables::DC_SIZE_LUMA
    } else {
        &tables::DC_SIZE_CHROMA
    };
    st.w.code(code_of(table, size as u8));
    if size > 0 {
        let bits = if diff > 0 {
            diff
        } else {
            diff + (1 << size) - 1
        };
        st.w.put(size, bits as u32);
    }
}

/// Writes the macroblock's coded block pattern and blocks.
pub(super) fn write(st: &mut Stream, s: &mut Slice, kind: MbType) {
    let count = if st.four22 { 8 } else { 6 };
    let mut coded = if kind & INTRA != 0 {
        (1u32 << count) - 1
    } else {
        0
    };
    if kind & PATTERN != 0 {
        // Any pattern but none at all, which 4:2:0 doesn't allow.
        coded = 1 + st.rng.below((1 << count) - 1);
        let cbp420 = (0..6).fold(0u8, |m, i| m | (((coded >> i) & 1) as u8) << (5 - i));
        st.w.code(code_of(&tables::PATTERN_420, cbp420));
        if st.four22 {
            st.w.put(2, ((coded >> 6) & 1) << 1 | ((coded >> 7) & 1));
        }
    }
    for b in 0..count {
        if coded & (1 << b) == 0 {
            continue;
        }
        if kind & INTRA != 0 {
            // A DC value of 16 to 239: F[0][0] = 8 × value, a whole number of samples.
            let cc = if b < 4 { 0 } else { 1 + (b & 1) };
            let value = st.rng.range(16, 239);
            dc(st, b < 4, value - s.dc[cc]);
            s.dc[cc] = value;
        } else {
            // Run 0, level ±1 or ±2: F[0][0] = (2 × level ± 1) × 8 at quantiser scale 16.
            match st.rng.below(4) {
                0 => st.w.code("10"),
                1 => st.w.code("11"),
                2 => st.w.code("0100 0"),
                _ => st.w.code("0100 1"),
            }
        }
        st.w.code("10"); // End of block
    }
}
