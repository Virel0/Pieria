//! The deblocking filter's eight lines at once with NEON ([`crate::simd::deblock`]).

use std::arch::aarch64::{
    int16x8_t, vaddq_s16, vandq_s16, vbslq_s16, vcgtq_s16, vdupq_n_s16, vld1q_u16, vmaxq_s16,
    vmaxvq_u16, vminq_s16, vmvnq_s16, vorrq_s16, vreinterpretq_s16_s32, vreinterpretq_s16_s64,
    vreinterpretq_s16_u16, vreinterpretq_s32_s16, vreinterpretq_s64_s16, vreinterpretq_u16_s16,
    vshrq_n_s16, vst1q_u16, vsubq_s16, vzip1q_s16, vzip1q_s32, vzip1q_s64, vzip2q_s16, vzip2q_s32,
    vzip2q_s64,
};

/// Eight lines' values.
type V = int16x8_t;

#[inline]
#[target_feature(enable = "neon")]
fn splat(value: i16) -> V {
    vdupq_n_s16(value)
}

#[inline]
#[target_feature(enable = "neon")]
fn load(samples: &[u16; 8]) -> V {
    // SAFETY: the array holds the 8 values read.
    vreinterpretq_s16_u16(unsafe { vld1q_u16(samples.as_ptr()) })
}

#[inline]
#[target_feature(enable = "neon")]
fn store(v: V, samples: &mut [u16; 8]) {
    // SAFETY: the array holds the 8 values written.
    unsafe { vst1q_u16(samples.as_mut_ptr(), vreinterpretq_u16_s16(v)) }
}

#[inline]
#[target_feature(enable = "neon")]
fn add(a: V, b: V) -> V {
    vaddq_s16(a, b)
}

#[inline]
#[target_feature(enable = "neon")]
fn sub(a: V, b: V) -> V {
    vsubq_s16(a, b)
}

#[inline]
#[target_feature(enable = "neon")]
fn min(a: V, b: V) -> V {
    vminq_s16(a, b)
}

#[inline]
#[target_feature(enable = "neon")]
fn max(a: V, b: V) -> V {
    vmaxq_s16(a, b)
}

#[inline]
#[target_feature(enable = "neon")]
fn and(a: V, b: V) -> V {
    vandq_s16(a, b)
}

#[inline]
#[target_feature(enable = "neon")]
fn or(a: V, b: V) -> V {
    vorrq_s16(a, b)
}

#[inline]
#[target_feature(enable = "neon")]
fn not(a: V) -> V {
    vmvnq_s16(a)
}

#[inline]
#[target_feature(enable = "neon")]
fn apart(a: V, b: V) -> V {
    // The greater of the two differences, which Miri runs where it has no absolute
    // difference; both fit, as samples are of 10 bits at most.
    vmaxq_s16(vsubq_s16(a, b), vsubq_s16(b, a))
}

#[inline]
#[target_feature(enable = "neon")]
fn above(a: V, b: V) -> V {
    vreinterpretq_s16_u16(vcgtq_s16(a, b))
}

#[inline]
#[target_feature(enable = "neon")]
fn pick(mask: V, then: V, other: V) -> V {
    vbslq_s16(vreinterpretq_u16_s16(mask), then, other)
}

#[inline]
#[target_feature(enable = "neon")]
fn shr<const N: i32>(a: V) -> V {
    vshrq_n_s16::<N>(a)
}

#[inline]
#[target_feature(enable = "neon")]
fn any(a: V) -> bool {
    vmaxvq_u16(vreinterpretq_u16_s16(a)) != 0
}

#[inline]
#[target_feature(enable = "neon")]
fn zip16(a: V, b: V) -> (V, V) {
    (vzip1q_s16(a, b), vzip2q_s16(a, b))
}

#[inline]
#[target_feature(enable = "neon")]
fn zip32(a: V, b: V) -> (V, V) {
    let (a, b) = (vreinterpretq_s32_s16(a), vreinterpretq_s32_s16(b));
    (
        vreinterpretq_s16_s32(vzip1q_s32(a, b)),
        vreinterpretq_s16_s32(vzip2q_s32(a, b)),
    )
}

#[inline]
#[target_feature(enable = "neon")]
fn zip64(a: V, b: V) -> (V, V) {
    let (a, b) = (vreinterpretq_s64_s16(a), vreinterpretq_s64_s16(b));
    (
        vreinterpretq_s16_s64(vzip1q_s64(a, b)),
        vreinterpretq_s16_s64(vzip2q_s64(a, b)),
    )
}

crate::simd::deblock::kernel!("neon");

/// [`crate::simd::deblock::filter`] on aarch64.
pub(in crate::simd) fn deblock_eight(
    e: &mut crate::simd::deblock::Eight<'_>,
    limits: [i16; 3],
    depth: u8,
) -> bool {
    // SAFETY: `crate::simd` calls this only when matching a `Level` of NEON, which only
    // `level` and `levels` there make, after `is_aarch64_feature_detected!("neon")` said
    // the processor has it; the function called needs nothing else.
    unsafe { deblock_eight_inner(e, limits, depth) }
}
