//! The instructions the kernels for samples above 8 bits are written with, on aarch64: NEON.

use std::arch::aarch64::{
    int16x4_t, int32x4_t, uint16x8_t, vabdq_u16, vaddq_s32, vaddq_u16, vandq_u16, vbslq_u16,
    vcltq_s16, vcombine_s16, vcombine_u16, vcreate_u16, vdupq_n_s32, vdupq_n_u16, vget_high_s16,
    vget_low_s16, vld1_u16, vld1q_s16, vld1q_u16, vmaxq_s16, vmaxvq_u16, vminq_s16, vmlal_n_s16,
    vmull_n_s16, vmulq_n_u16, vqaddq_s16, vqmovn_s32, vreinterpretq_s16_u16, vreinterpretq_u16_s16,
    vreinterpretq_u16_u32, vreinterpretq_u16_u64, vreinterpretq_u32_u16, vreinterpretq_u64_u16,
    vrhaddq_u16, vshlq_n_u16, vshlq_s32, vshrq_n_s16, vshrq_n_u16, vst1q_u16, vsubq_u16,
    vzip1q_u16, vzip1q_u32, vzip1q_u64, vzip2q_u16, vzip2q_u32, vzip2q_u64,
};

use crate::sample::Deep;
pub(super) use crate::simd::aarch64::{idct4, idct8};

/// 8 lanes of 16 bits.
pub(super) type V = uint16x8_t;

/// 4 lanes of 32 bits, signed.
pub(super) type Wide = int32x4_t;

/// Functions of vectors to vectors, `$body` an instruction or two.
macro_rules! ops {
    ($($(#[$doc:meta])* $name:ident $(<$N:ident>)? ($($a:ident: $A:ty),*) -> $R:ty = $body:expr;)*) => {
        $($(#[$doc])*
        #[inline]
        #[target_feature(enable = "neon")]
        pub(super) fn $name$(<const $N: i32>)?($($a: $A),*) -> $R {
            $body
        })*
    };
}

ops! {
    /// Every lane `v`.
    splat(v: u16) -> V = vdupq_n_u16(v);
    /// Every lane `v`.
    splat_wide(v: i32) -> Wide = vdupq_n_s32(v);
    /// `a + b`, going round.
    add(a: V, b: V) -> V = vaddq_u16(a, b);
    /// `a - b`, going round.
    sub(a: V, b: V) -> V = vsubq_u16(a, b);
    /// `a + b` of signed lanes, kept within 16 bits.
    add_signed(a: V, b: V) -> V =
        vreinterpretq_u16_s16(vqaddq_s16(vreinterpretq_s16_u16(a), vreinterpretq_s16_u16(b)));
    /// `a * b`, going round.
    times(a: V, b: u16) -> V = vmulq_n_u16(a, b);
    /// `a << N`.
    shl<N>(a: V) -> V = vshlq_n_u16::<N>(a);
    /// `a >> N`, unsigned.
    shr<N>(a: V) -> V = vshrq_n_u16::<N>(a);
    /// `a >> N`, signed.
    sar<N>(a: V) -> V = vreinterpretq_u16_s16(vshrq_n_s16::<N>(vreinterpretq_s16_u16(a)));
    /// The lesser, signed.
    min(a: V, b: V) -> V =
        vreinterpretq_u16_s16(vminq_s16(vreinterpretq_s16_u16(a), vreinterpretq_s16_u16(b)));
    /// The greater, signed.
    max(a: V, b: V) -> V =
        vreinterpretq_u16_s16(vmaxq_s16(vreinterpretq_s16_u16(a), vreinterpretq_s16_u16(b)));
    /// The mean, rounded up, unsigned.
    mean(a: V, b: V) -> V = vrhaddq_u16(a, b);
    /// How far apart, unsigned.
    apart(a: V, b: V) -> V = vabdq_u16(a, b);
    /// All ones where `a < b`, signed, else 0.
    less(a: V, b: V) -> V = vcltq_s16(vreinterpretq_s16_u16(a), vreinterpretq_s16_u16(b));
    /// The bits both have.
    and(a: V, b: V) -> V = vandq_u16(a, b);
    /// `a` where `mask` is all ones, `b` where it is 0.
    select(mask: V, a: V, b: V) -> V = vbslq_u16(mask, a, b);
    /// Whether any lane isn't 0.
    any(a: V) -> bool = vmaxvq_u16(a) != 0;
    /// The low lanes of `a` and `b` by turns.
    low16(a: V, b: V) -> V = vzip1q_u16(a, b);
    /// The high lanes of `a` and `b` by turns.
    high16(a: V, b: V) -> V = vzip2q_u16(a, b);
    /// The low pairs of lanes of `a` and `b` by turns.
    low32(a: V, b: V) -> V =
        vreinterpretq_u16_u32(vzip1q_u32(vreinterpretq_u32_u16(a), vreinterpretq_u32_u16(b)));
    /// The high pairs of lanes of `a` and `b` by turns.
    high32(a: V, b: V) -> V =
        vreinterpretq_u16_u32(vzip2q_u32(vreinterpretq_u32_u16(a), vreinterpretq_u32_u16(b)));
    /// The low half of `a`, then `b`'s.
    low64(a: V, b: V) -> V =
        vreinterpretq_u16_u64(vzip1q_u64(vreinterpretq_u64_u16(a), vreinterpretq_u64_u16(b)));
    /// The high half of `a`, then `b`'s.
    high64(a: V, b: V) -> V =
        vreinterpretq_u16_u64(vzip2q_u64(vreinterpretq_u64_u16(a), vreinterpretq_u64_u16(b)));
    /// `a + b`.
    add_wide(a: Wide, b: Wide) -> Wide = vaddq_s32(a, b);
    /// `a >> by`, signed. A shift left by a negative count is an arithmetic shift right.
    sar_wide(a: Wide, by: i32) -> Wide = vshlq_s32(a, vdupq_n_s32(-by));
    /// `a`'s lanes then `b`'s, each kept within 16 bits, signed.
    narrow(a: Wide, b: Wide) -> V =
        vreinterpretq_u16_s16(vcombine_s16(vqmovn_s32(a), vqmovn_s32(b)));
}

/// `a * m + b * n` of signed lanes: the low four, then the high four.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn products(a: V, b: V, [m, n]: [i16; 2]) -> [Wide; 2] {
    let (a, b) = (vreinterpretq_s16_u16(a), vreinterpretq_s16_u16(b));
    let half = |a: int16x4_t, b: int16x4_t| vmlal_n_s16(vmull_n_s16(a, m), b, n);
    [
        half(vget_low_s16(a), vget_low_s16(b)),
        half(vget_high_s16(a), vget_high_s16(b)),
    ]
}

/// Eight samples.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn load<const B: u32>(s: &[Deep<B>; 8]) -> V {
    // SAFETY: the load reads the 8 numbers of an array of 8, which are `u16`s
    // (`repr(transparent)`).
    unsafe { vld1q_u16(s.as_ptr().cast::<u16>()) }
}

/// Four samples, zeros after them.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn load4<const B: u32>(s: &[Deep<B>; 4]) -> V {
    // SAFETY: as for `load`, of 4.
    let low = unsafe { vld1_u16(s.as_ptr().cast::<u16>()) };
    vcombine_u16(low, vcreate_u16(0))
}

/// Eight signed numbers.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn load_signed(s: &[i16; 8]) -> V {
    // SAFETY: the load reads the 8 numbers of an array of 8.
    vreinterpretq_u16_s16(unsafe { vld1q_s16(s.as_ptr()) })
}

/// The lanes as samples, which they are.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn store<const B: u32>(v: V) -> [Deep<B>; 8] {
    let mut s = [Deep(0); 8];
    // SAFETY: the store writes the 8 numbers of an array of 8, which are `u16`s.
    unsafe { vst1q_u16(s.as_mut_ptr().cast::<u16>(), v) };
    s
}
