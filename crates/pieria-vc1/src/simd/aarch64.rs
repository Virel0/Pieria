//! The instructions the kernels are written over, as NEON has them.

use std::arch::aarch64::*;

/// Sixteen bytes.
pub(super) type V = uint8x16_t;
/// Eight numbers of 16 bits.
pub(super) type W = int16x8_t;
/// Four numbers of 32 bits.
pub(super) type D = int32x4_t;

/// Whether the processor has the instructions.
#[inline(always)]
pub(super) fn has_vectors() -> bool {
    std::arch::is_aarch64_feature_detected!("neon")
}

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn load(from: [u8; 16]) -> V {
    // SAFETY: the array has the 16 bytes read, and the load needs no alignment.
    unsafe { vld1q_u8(from.as_ptr()) }
}

/// Eight bytes, and zeros after them.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn load8(from: [u8; 8]) -> V {
    vcombine_u8(vcreate_u8(u64::from_le_bytes(from)), vdup_n_u8(0))
}

/// Eight bytes and eight more.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn load_two(low: [u8; 8], high: [u8; 8]) -> V {
    vcombine_u8(
        vcreate_u8(u64::from_le_bytes(low)),
        vcreate_u8(u64::from_le_bytes(high)),
    )
}

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn bytes16(v: V) -> [u8; 16] {
    let mut to = [0; 16];
    // SAFETY: the array has the 16 bytes written, and the store needs no alignment.
    unsafe { vst1q_u8(to.as_mut_ptr(), v) };
    to
}

/// The first eight bytes.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn bytes8(v: V) -> [u8; 8] {
    vgetq_lane_u64::<0>(vreinterpretq_u64_u8(v)).to_le_bytes()
}

/// The last eight.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn bytes8_high(v: V) -> [u8; 8] {
    vgetq_lane_u64::<1>(vreinterpretq_u64_u8(v)).to_le_bytes()
}

/// The bytes of the two by turns: those of their first halves, then of their second.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn mixed(a: V, b: V) -> [V; 2] {
    [vzip1q_u8(a, b), vzip2q_u8(a, b)]
}

/// Bytes as numbers of 16 bits, and back.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn as_words(a: V) -> W {
    vreinterpretq_s16_u8(a)
}

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn as_bytes(a: W) -> V {
    vreinterpretq_u8_s16(a)
}

/// The bytes of the first half and those of the second by turns.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn halves_mixed(a: V) -> V {
    vzip1q_u8(a, vextq_u8::<8>(a, a))
}

/// The first eight bytes as numbers.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn wide(a: V) -> W {
    vreinterpretq_s16_u16(vmovl_u8(vget_low_u8(a)))
}

/// The last eight.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn wide_high(a: V) -> W {
    vreinterpretq_s16_u16(vmovl_high_u8(a))
}

/// The averages of bytes, rounded up.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn averages(a: V, b: V) -> V {
    vrhaddq_u8(a, b)
}

/// Weights for pairs of bytes, neither below 0 or past 127.
#[derive(Clone, Copy)]
pub(super) struct Pair(V, V);

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn pair(x: i16, y: i16) -> Pair {
    Pair(vdupq_n_u8(x as u8), vdupq_n_u8(y as u8))
}

/// The first eight bytes of `a` times the first weight and those of `b` times the second: the
/// sums fit 16 bits.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn weighed(a: V, b: V, by: Pair) -> W {
    let sum = vmull_u8(vget_low_u8(a), vget_low_u8(by.0));
    vreinterpretq_s16_u16(vmlal_u8(sum, vget_low_u8(b), vget_low_u8(by.1)))
}

/// The same of the last eight.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn weighed_high(a: V, b: V, by: Pair) -> W {
    vreinterpretq_s16_u16(vmlal_high_u8(vmull_high_u8(a, by.0), b, by.1))
}

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn words(v: i16) -> W {
    vdupq_n_s16(v)
}

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn load_words(from: &[i16; 8]) -> W {
    // SAFETY: the array has the eight numbers read.
    unsafe { vld1q_s16(from.as_ptr()) }
}

/// Four numbers, and zeros after them.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn load_four(from: &[i16; 4]) -> W {
    // SAFETY: the array has the four numbers read.
    unsafe { vcombine_s16(vld1_s16(from.as_ptr()), vdup_n_s16(0)) }
}

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn store_words(to: &mut [i16; 8], v: W) {
    // SAFETY: the array has the eight numbers written.
    unsafe { vst1q_s16(to.as_mut_ptr(), v) }
}

/// The first four numbers.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn store_four(to: &mut [i16; 4], v: W) {
    // SAFETY: the array has the four numbers written.
    unsafe { vst1_s16(to.as_mut_ptr(), vget_low_s16(v)) }
}

/// The sums, wrapping.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn plus(a: W, b: W) -> W {
    vaddq_s16(a, b)
}

/// The sums, held to 16 bits.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn plus_held(a: W, b: W) -> W {
    vqaddq_s16(a, b)
}

/// The differences, wrapping.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn minus(a: W, b: W) -> W {
    vsubq_s16(a, b)
}

/// The products with `by`, wrapping.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn times(a: W, by: i16) -> W {
    vmulq_n_s16(a, by)
}

/// Each without its sign.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn sizes(a: W) -> W {
    vabsq_s16(a)
}

/// The smaller of each two.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn least(a: W, b: W) -> W {
    vminq_s16(a, b)
}

/// All ones where a number of `a` is above `b`'s.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn above(a: W, b: W) -> W {
    vreinterpretq_s16_u16(vcgtq_s16(a, b))
}

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn and(a: W, b: W) -> W {
    vandq_s16(a, b)
}

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn or(a: W, b: W) -> W {
    vorrq_s16(a, b)
}

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn xor(a: W, b: W) -> W {
    veorq_s16(a, b)
}

/// Whether any bit is set.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn any(a: W) -> bool {
    vmaxvq_u32(vreinterpretq_u32_s16(a)) != 0
}

/// Each shifted right by `N`, its sign kept.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn shifted<const N: i32>(a: W) -> W {
    vshrq_n_s16::<N>(a)
}

/// A shift known only when it runs.
#[derive(Clone, Copy)]
pub(super) struct Shift(W);

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn shift(by: i16) -> Shift {
    Shift(vdupq_n_s16(-by))
}

/// Each shifted right, its sign kept.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn shifted_by(a: W, by: Shift) -> W {
    vshlq_s16(a, by.0)
}

/// The third number of each four, four times.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn thirds(a: W) -> W {
    let twos = vreinterpretq_s32_s16(a);
    let twos = vreinterpretq_s16_s32(vtrn2q_s32(twos, twos));
    vtrn1q_s16(twos, twos)
}

/// The numbers from byte `B` of `a` on, and then the first of `b`.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn from_byte<const B: i32>(a: W, b: W) -> W {
    vreinterpretq_s16_u8(vextq_u8::<B>(
        vreinterpretq_u8_s16(a),
        vreinterpretq_u8_s16(b),
    ))
}

/// Numbers as bytes, held to their range.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn held(a: W, b: W) -> V {
    vqmovun_high_s16(vqmovun_s16(a), b)
}

/// Numbers, 128 added to each, as bytes, held to their range.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn held_around(a: W, b: W) -> V {
    let bytes = vqmovn_high_s16(vqmovn_s16(a), b);
    veorq_u8(vreinterpretq_u8_s8(bytes), vdupq_n_u8(0x80))
}

/// The numbers of the two by turns, one, two or four at a time: those of their first halves, then
/// of their second.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn mixed_ones(a: W, b: W) -> [W; 2] {
    [vzip1q_s16(a, b), vzip2q_s16(a, b)]
}

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn mixed_twos(a: W, b: W) -> [W; 2] {
    let (a, b) = (vreinterpretq_s32_s16(a), vreinterpretq_s32_s16(b));
    [
        vreinterpretq_s16_s32(vzip1q_s32(a, b)),
        vreinterpretq_s16_s32(vzip2q_s32(a, b)),
    ]
}

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn mixed_fours(a: W, b: W) -> [W; 2] {
    let (a, b) = (vreinterpretq_s64_s16(a), vreinterpretq_s64_s16(b));
    [
        vreinterpretq_s16_s64(vzip1q_s64(a, b)),
        vreinterpretq_s16_s64(vzip2q_s64(a, b)),
    ]
}

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn doubles(v: i32) -> D {
    vdupq_n_s32(v)
}

/// The first four numbers of `a` times `x` and those of `b` times `y`, added.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn products(a: W, b: W, x: i16, y: i16) -> D {
    let by = (vdup_n_s16(x), vdup_n_s16(y));
    vmlal_s16(vmull_s16(vget_low_s16(a), by.0), vget_low_s16(b), by.1)
}

/// The same of the last four.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn products_high(a: W, b: W, x: i16, y: i16) -> D {
    let by = (vdupq_n_s16(x), vdupq_n_s16(y));
    vmlal_high_s16(vmull_high_s16(a, by.0), b, by.1)
}

/// The sums and the differences of numbers of 32 bits.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn added(a: D, b: D) -> D {
    vaddq_s32(a, b)
}

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn taken(a: D, b: D) -> D {
    vsubq_s32(a, b)
}

/// Each shifted right by 3, the lowest 16 bits kept.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn eighths(a: D, b: D) -> W {
    vshrn_high_n_s32::<3>(vshrn_n_s32::<3>(a), b)
}

/// Each shifted right by 7: the results fit 16 bits.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn shifted_7(a: D, b: D) -> W {
    vshrn_high_n_s32::<7>(vshrn_n_s32::<7>(a), b)
}
