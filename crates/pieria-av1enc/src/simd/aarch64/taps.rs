//! The second pass of the eight-tap filter with NEON: eight columns at a time, each tap's
//! row times the tap added into two registers of 32-bit sums, which the compiler's code
//! for the twin makes of twice the instructions.

use std::arch::aarch64::{
    int16x8_t, vcombine_u16, vdupq_n_s32, vdupq_n_u16, vget_low_s16, vld1q_s16, vminq_u16,
    vmlal_high_n_s16, vmlal_n_s16, vqrshrun_n_s32, vst1q_u16,
};

use crate::simd::taps::down_twin;

/// [`crate::simd::taps::down`] on aarch64, for widths that are multiples of 8.
pub(in crate::simd) fn down(
    input: &[i16],
    (w, h): (usize, usize),
    taps: &[i16; 8],
    max: u16,
    out: &mut [u16],
) {
    neon!(down_neon(input, (w, h), taps, max, out));
}

/// Eight values as a register.
#[inline]
#[target_feature(enable = "neon")]
fn load(v: &[i16; 8]) -> int16x8_t {
    // SAFETY: the array holds the 8 values read.
    unsafe { vld1q_s16(v.as_ptr()) }
}

/// [`crate::simd::taps::down`] with NEON. A sum stays under 2^24, as the twin's does, and
/// the narrowing shift rounds it by 11 bits and holds it at 0 or more; `max` is under 2^15.
#[target_feature(enable = "neon")]
fn down_neon(input: &[i16], (w, h): (usize, usize), taps: &[i16; 8], max: u16, out: &mut [u16]) {
    if w == 0 || w % 8 != 0 {
        return down_twin(input, (w, h), taps, max, out);
    }
    let most = vdupq_n_u16(max);
    for (r, line) in out.chunks_mut(w).take(h).enumerate() {
        // The eight rows a sum reads, each cut to the width once.
        let row = |t: usize| input.get((r + t) * w..).and_then(|v| v.get(..w));
        let rows: [&[i16]; 8] = std::array::from_fn(|t| row(t).unwrap_or(&[]));
        for (x, o) in line.as_chunks_mut::<8>().0.iter_mut().enumerate() {
            let (mut low, mut high) = (vdupq_n_s32(0), vdupq_n_s32(0));
            for (row, &tap) in rows.iter().zip(taps) {
                let Some(v) = row.as_chunks::<8>().0.get(x) else {
                    return;
                };
                let v = load(v);
                low = vmlal_n_s16(low, vget_low_s16(v), tap);
                high = vmlal_high_n_s16(high, v, tap);
            }
            let made = vcombine_u16(vqrshrun_n_s32::<11>(low), vqrshrun_n_s32::<11>(high));
            // SAFETY: the array holds the 8 values written.
            unsafe { vst1q_u16(o.as_mut_ptr(), vminq_u16(made, most)) };
        }
    }
}
