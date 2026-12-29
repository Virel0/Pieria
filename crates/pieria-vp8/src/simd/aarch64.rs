//! The instructions the kernels are written over, as NEON has them.

use std::arch::aarch64::*;

/// Sixteen bytes.
pub(super) type V = uint8x16_t;
/// Eight numbers of 16 bits.
pub(super) type W = int16x8_t;

/// Whether the processor has the instructions.
#[inline(always)]
pub(super) fn has_vectors() -> bool {
    std::arch::is_aarch64_feature_detected!("neon")
}

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn splat(v: u8) -> V {
    vdupq_n_u8(v)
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

/// The first four.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn bytes4(v: V) -> [u8; 4] {
    vgetq_lane_u32::<0>(vreinterpretq_u32_u8(v)).to_le_bytes()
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

/// The bytes of the two by turns, two at a time: those of their first halves, then of their second.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn mixed_pairs(a: V, b: V) -> [V; 2] {
    let (a, b) = (vreinterpretq_u16_u8(a), vreinterpretq_u16_u8(b));
    [
        vreinterpretq_u8_u16(vzip1q_u16(a, b)),
        vreinterpretq_u8_u16(vzip2q_u16(a, b)),
    ]
}

/// The bytes four at a time.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn fours(a: V) -> [[u8; 4]; 4] {
    let a = vreinterpretq_u32_u8(a);
    [
        vgetq_lane_u32::<0>(a).to_le_bytes(),
        vgetq_lane_u32::<1>(a).to_le_bytes(),
        vgetq_lane_u32::<2>(a).to_le_bytes(),
        vgetq_lane_u32::<3>(a).to_le_bytes(),
    ]
}

/// How far apart each two bytes are.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn apart(a: V, b: V) -> V {
    vabdq_u8(a, b)
}

/// The larger of each two bytes.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn most(a: V, b: V) -> V {
    vmaxq_u8(a, b)
}

/// The sums of bytes, 255 at most.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn plus_capped(a: V, b: V) -> V {
    vqaddq_u8(a, b)
}

/// The differences of bytes, 0 at least.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn minus_capped(a: V, b: V) -> V {
    vqsubq_u8(a, b)
}

/// Numbers as bytes, held to their range; twice.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn held(a: W) -> V {
    vcombine_u8(vqmovun_s16(a), vqmovun_s16(a))
}

/// Half of each byte, rounded down.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn halved(a: V) -> V {
    vshrq_n_u8::<1>(a)
}

/// All ones where a byte is no more than the other's.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn at_most(a: V, b: V) -> V {
    vcleq_u8(a, b)
}

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn and(a: V, b: V) -> V {
    vandq_u8(a, b)
}

/// The bits of `a` that `mask` hasn't.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn without(a: V, mask: V) -> V {
    vbicq_u8(a, mask)
}

/// Bytes as numbers around 0, and back.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn turned(a: V) -> V {
    veorq_u8(a, vdupq_n_u8(0x80))
}

/// Whether any bit is set.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn any(a: V) -> bool {
    vmaxvq_u8(a) != 0
}

#[inline]
#[target_feature(enable = "neon")]
fn signed(a: V) -> int8x16_t {
    vreinterpretq_s8_u8(a)
}

#[inline]
#[target_feature(enable = "neon")]
fn bytes(a: int8x16_t) -> V {
    vreinterpretq_u8_s8(a)
}

/// The sums of signed bytes, held to their range.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn signed_plus(a: V, b: V) -> V {
    bytes(vqaddq_s8(signed(a), signed(b)))
}

/// The differences of signed bytes, held to their range.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn signed_minus(a: V, b: V) -> V {
    bytes(vqsubq_s8(signed(a), signed(b)))
}

/// Each signed byte shifted right by 3.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn signed_eighth(a: V) -> V {
    bytes(vshrq_n_s8::<3>(signed(a)))
}

/// Each signed byte, 1 added, shifted right by 1.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn signed_half_up(a: V) -> V {
    bytes(vrshrq_n_s8::<1>(signed(a)))
}

/// Signed bytes as numbers of 16 bits: the first eight, then the others.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn widened(a: V) -> [W; 2] {
    let a = signed(a);
    [vmovl_s8(vget_low_s8(a)), vmovl_high_s8(a)]
}

/// Numbers as signed bytes, held to their range.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn narrowed([a, b]: [W; 2]) -> V {
    bytes(vcombine_s8(vqmovn_s16(a), vqmovn_s16(b)))
}

/// Weights for pairs of bytes: `x`, and `y` added or, if `LESS`, taken off. Neither is below 0 or past
/// 127.
#[derive(Clone, Copy)]
pub(super) struct Pair(V, V);

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn pair<const LESS: bool>(x: i16, y: i16) -> Pair {
    Pair(vdupq_n_u8(x as u8), vdupq_n_u8(y as u8))
}

/// The first eight bytes of `a` times the first weight, with those of `b` times the second added or
/// taken off: the results fit 16 bits.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn weighed<const LESS: bool>(a: V, b: V, by: Pair) -> W {
    let sum = vmull_u8(vget_low_u8(a), vget_low_u8(by.0));
    let (b, by) = (vget_low_u8(b), vget_low_u8(by.1));
    vreinterpretq_s16_u16(if LESS {
        vmlsl_u8(sum, b, by)
    } else {
        vmlal_u8(sum, b, by)
    })
}

/// The same of the last eight.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn weighed_high<const LESS: bool>(a: V, b: V, by: Pair) -> W {
    let sum = vmull_high_u8(a, by.0);
    vreinterpretq_s16_u16(if LESS {
        vmlsl_high_u8(sum, b, by.1)
    } else {
        vmlal_high_u8(sum, b, by.1)
    })
}

/// The numbers shifted right by 7 as bytes, held to their range.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn scaled_down([a, b]: [W; 2]) -> V {
    vqshrun_high_n_s16::<7>(vqshrun_n_s16::<7>(a), b)
}

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn words(v: i16) -> W {
    vdupq_n_s16(v)
}

/// Four numbers and four more.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn load_fours(low: &[i16; 4], high: &[i16; 4]) -> W {
    // SAFETY: each array has the four numbers read.
    unsafe { vcombine_s16(vld1_s16(low.as_ptr()), vld1_s16(high.as_ptr())) }
}

/// The sums, wrapping.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn plus(a: W, b: W) -> W {
    vaddq_s16(a, b)
}

/// The differences, wrapping.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn minus(a: W, b: W) -> W {
    vsubq_s16(a, b)
}

/// The sums, held to 16 bits.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn plus_held(a: W, b: W) -> W {
    vqaddq_s16(a, b)
}

/// The products with `by`, wrapping.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn times(a: W, by: i16) -> W {
    vmulq_n_s16(a, by)
}

/// The upper 16 bits of the products with `by`.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn times_high(a: W, by: i16) -> W {
    // Twice the product's upper bits, halved: what that drops is dropped anyway.
    vshrq_n_s16::<1>(vqdmulhq_n_s16(a, by))
}

/// Each shifted right by 3, and by 7.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn eighth(a: W) -> W {
    vshrq_n_s16::<3>(a)
}

#[inline]
#[target_feature(enable = "neon")]
pub(super) fn shifted_7(a: W) -> W {
    vshrq_n_s16::<7>(a)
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

/// The first eight bytes with a number added to each, held to a byte's range; twice.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn added(a: V, b: W) -> V {
    let sum = vqaddq_s16(vreinterpretq_s16_u16(vmovl_u8(vget_low_u8(a))), b);
    let sum = vqmovun_s16(sum);
    vcombine_u8(sum, sum)
}
