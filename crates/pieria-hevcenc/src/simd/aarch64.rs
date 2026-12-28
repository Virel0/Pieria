//! aarch64: NEON, which every aarch64 processor has; checked for at run time all the same.

use std::arch::aarch64::{
    int16x8_t, vabsq_s16, vaddq_s16, vaddq_u32, vaddvq_u32, vdupq_n_u32, vld1q_s16, vpaddlq_u16,
    vreinterpretq_s16_s64, vreinterpretq_s32_s16, vreinterpretq_s64_s32, vreinterpretq_u16_s16,
    vsubq_s16, vtrn1q_s16, vtrn1q_s32, vtrn1q_s64, vtrn2q_s16, vtrn2q_s32, vtrn2q_s64,
};

/// Calls a function compiled for NEON.
macro_rules! neon {
    ($call:expr) => {
        // SAFETY: `super` calls this only when matching a `Level` of NEON, which only
        // `super::level` and `super::sets` make, after `is_aarch64_feature_detected!("neon")`
        // said the processor has it; the function called needs nothing else.
        unsafe { $call }
    };
}

/// [`crate::pixels::hadamard_twin`] on aarch64.
#[inline(always)]
pub(super) fn hadamard(block: &[[i16; 8]; 8]) -> u32 {
    neon!(hadamard_neon(block))
}

/// The Hadamard transform of eight lines, lane by lane.
#[inline]
#[target_feature(enable = "neon")]
fn down([a, b, c, d, e, f, g, h]: [int16x8_t; 8]) -> [int16x8_t; 8] {
    let both = |a, b| (vaddq_s16(a, b), vsubq_s16(a, b));
    let ((a, e), (b, f), (c, g), (d, h)) = (both(a, e), both(b, f), both(c, g), both(d, h));
    let ((a, c), (b, d), (e, g), (f, h)) = (both(a, c), both(b, d), both(e, g), both(f, h));
    let ((a, b), (c, d), (e, f), (g, h)) = (both(a, b), both(c, d), both(e, f), both(g, h));
    [a, b, c, d, e, f, g, h]
}

/// Lines for columns.
#[inline]
#[target_feature(enable = "neon")]
fn turned([a, b, c, d, e, f, g, h]: [int16x8_t; 8]) -> [int16x8_t; 8] {
    let pairs = |a, b| {
        let (first, second) = (vtrn1q_s16(a, b), vtrn2q_s16(a, b));
        (vreinterpretq_s32_s16(first), vreinterpretq_s32_s16(second))
    };
    let ((a, b), (c, d), (e, f), (g, h)) = (pairs(a, b), pairs(c, d), pairs(e, f), pairs(g, h));
    let fours = |a, b| {
        let (first, second) = (vtrn1q_s32(a, b), vtrn2q_s32(a, b));
        (vreinterpretq_s64_s32(first), vreinterpretq_s64_s32(second))
    };
    let ((a, c), (b, d), (e, g), (f, h)) = (fours(a, c), fours(b, d), fours(e, g), fours(f, h));
    let eights = |a, b| {
        let (first, second) = (vtrn1q_s64(a, b), vtrn2q_s64(a, b));
        (vreinterpretq_s16_s64(first), vreinterpretq_s16_s64(second))
    };
    let ((a, e), (b, f), (c, g), (d, h)) = (eights(a, e), eights(b, f), eights(c, g), eights(d, h));
    [a, b, c, d, e, f, g, h]
}

/// Differences of samples of 8 bits come to at most 16320 a lane, so 16 bits hold every step.
#[inline]
#[target_feature(enable = "neon")]
fn hadamard_neon(block: &[[i16; 8]; 8]) -> u32 {
    // SAFETY: each array holds the 8 numbers read.
    let lines = block
        .each_ref()
        .map(|line| unsafe { vld1q_s16(line.as_ptr()) });
    let mut sum = vdupq_n_u32(0);
    for line in down(turned(down(lines))) {
        sum = vaddq_u32(sum, vpaddlq_u16(vreinterpretq_u16_s16(vabsq_s16(line))));
    }
    vaddvq_u32(sum)
}
