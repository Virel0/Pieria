//! aarch64: NEON, which every aarch64 processor has, and PMULL, part of the cryptography
//! extension some lack; both are checked for at run time.

use std::arch::aarch64::{
    int32x4_t, vaddvq_s32, vandq_s32, vdupq_n_s32, vget_low_s16, vld1q_s16, vld1q_s32, vmlaq_s32,
    vmovl_high_s16, vmovl_s16, vmull_p64, vshrq_n_s32,
};

use super::SPLIT;

/// Whether the processor has NEON: always, on aarch64, which the compiler assumes, but checked
/// like every other feature here.
pub(super) fn has_neon() -> bool {
    std::arch::is_aarch64_feature_detected!("neon")
}

/// [`super::Far::sum`] on aarch64.
#[inline(always)]
pub(super) fn far_sum(lanes: &[i16; 32], window: &[i32]) -> i64 {
    // SAFETY: `sum_neon` only needs NEON, which every aarch64 processor has, and a `Far` is
    // only made once `has_neon` said so.
    unsafe { sum_neon(lanes, window) }
}

/// [`super::Far::sum`] with NEON: four samples at a time, split as [`SPLIT`] says (every `Far`
/// on aarch64 is), their low bits and the rest each times four coefficients, into four 32-bit
/// sums each.
#[inline]
#[target_feature(enable = "neon")]
fn sum_neon(lanes: &[i16; 32], window: &[i32]) -> i64 {
    let (groups, _) = window.as_chunks::<8>();
    let (lanes, _) = lanes.as_chunks::<8>();
    let low_bits = vdupq_n_s32((1 << SPLIT) - 1);
    let (mut low, mut high) = (vdupq_n_s32(0), vdupq_n_s32(0));
    for (samples, coefficients) in groups.iter().zip(lanes) {
        // SAFETY: each load reads 8 numbers from an array of 8, or 4 from the first or last
        // half of one.
        let (c, a, b) = unsafe {
            (
                vld1q_s16(coefficients.as_ptr()),
                vld1q_s32(samples.as_ptr()),
                vld1q_s32(samples.as_ptr().add(4)),
            )
        };
        let (ca, cb): (int32x4_t, int32x4_t) = (vmovl_s16(vget_low_s16(c)), vmovl_high_s16(c));
        low = vmlaq_s32(low, vandq_s32(a, low_bits), ca);
        low = vmlaq_s32(low, vandq_s32(b, low_bits), cb);
        high = vmlaq_s32(high, vshrq_n_s32::<{ SPLIT as i32 }>(a), ca);
        high = vmlaq_s32(high, vshrq_n_s32::<{ SPLIT as i32 }>(b), cb);
    }
    (i64::from(vaddvq_s32(high)) << SPLIT) + i64::from(vaddvq_s32(low))
}

/// [`super::fold_crc16`] on aarch64.
pub(super) fn fold_crc16(data: &[u8]) -> Option<([u8; 16], &[u8])> {
    if !std::arch::is_aarch64_feature_detected!("aes") {
        return None;
    }
    // SAFETY: `fold_pmull` only needs PMULL, which comes with the "aes" feature, and the
    // processor was just found to have it.
    Some(unsafe { fold_pmull(data) })
}

/// [`super::fold`] with PMULL.
#[target_feature(enable = "aes")]
fn fold_pmull(data: &[u8]) -> ([u8; 16], &[u8]) {
    super::fold(data, |a, b| vmull_p64(a, b))
}
