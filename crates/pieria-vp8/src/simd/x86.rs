//! The instructions the kernels are written over, as SSE4.1 has them.

use std::arch::x86_64::*;

/// Sixteen bytes.
pub(super) type V = __m128i;
/// Eight numbers of 16 bits.
pub(super) type W = __m128i;

/// Whether the processor has the instructions.
#[inline(always)]
pub(super) fn has_vectors() -> bool {
    std::arch::is_x86_feature_detected!("sse4.1")
}

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn splat(v: u8) -> V {
    _mm_set1_epi8(v as i8)
}

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn load(from: [u8; 16]) -> V {
    // SAFETY: the array has the 16 bytes read, and the load needs no alignment.
    unsafe { _mm_loadu_si128(from.as_ptr().cast()) }
}

/// Eight bytes, and zeros after them.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn load8(from: [u8; 8]) -> V {
    _mm_cvtsi64_si128(i64::from_le_bytes(from))
}

/// Eight bytes and eight more.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn load_two(low: [u8; 8], high: [u8; 8]) -> V {
    _mm_unpacklo_epi64(load8(low), load8(high))
}

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn bytes16(v: V) -> [u8; 16] {
    let mut to = [0; 16];
    // SAFETY: the array has the 16 bytes written, and the store needs no alignment.
    unsafe { _mm_storeu_si128(to.as_mut_ptr().cast(), v) };
    to
}

/// The first eight bytes.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn bytes8(v: V) -> [u8; 8] {
    _mm_cvtsi128_si64(v).to_le_bytes()
}

/// The first four.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn bytes4(v: V) -> [u8; 4] {
    _mm_cvtsi128_si32(v).to_le_bytes()
}

/// The last eight.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn bytes8_high(v: V) -> [u8; 8] {
    _mm_extract_epi64::<1>(v).to_le_bytes()
}

/// The bytes of the two by turns: those of their first halves, then of their second.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn mixed(a: V, b: V) -> [V; 2] {
    [_mm_unpacklo_epi8(a, b), _mm_unpackhi_epi8(a, b)]
}

/// The bytes of the two by turns, two at a time: those of their first halves, then of their second.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn mixed_pairs(a: V, b: V) -> [V; 2] {
    [_mm_unpacklo_epi16(a, b), _mm_unpackhi_epi16(a, b)]
}

/// The bytes four at a time.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn fours(a: V) -> [[u8; 4]; 4] {
    [
        _mm_cvtsi128_si32(a).to_le_bytes(),
        _mm_extract_epi32::<1>(a).to_le_bytes(),
        _mm_extract_epi32::<2>(a).to_le_bytes(),
        _mm_extract_epi32::<3>(a).to_le_bytes(),
    ]
}

/// How far apart each two bytes are.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn apart(a: V, b: V) -> V {
    _mm_or_si128(_mm_subs_epu8(a, b), _mm_subs_epu8(b, a))
}

/// The larger of each two bytes.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn most(a: V, b: V) -> V {
    _mm_max_epu8(a, b)
}

/// The sums of bytes, 255 at most.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn plus_capped(a: V, b: V) -> V {
    _mm_adds_epu8(a, b)
}

/// The differences of bytes, 0 at least.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn minus_capped(a: V, b: V) -> V {
    _mm_subs_epu8(a, b)
}

/// Numbers as bytes, held to their range; twice.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn held(a: W) -> V {
    _mm_packus_epi16(a, a)
}

/// Half of each byte, rounded down.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn halved(a: V) -> V {
    _mm_and_si128(_mm_srli_epi16::<1>(a), _mm_set1_epi8(0x7F))
}

/// All ones where a byte is no more than the other's.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn at_most(a: V, b: V) -> V {
    _mm_cmpeq_epi8(_mm_subs_epu8(a, b), _mm_setzero_si128())
}

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn and(a: V, b: V) -> V {
    _mm_and_si128(a, b)
}

/// The bits of `a` that `mask` hasn't.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn without(a: V, mask: V) -> V {
    _mm_andnot_si128(mask, a)
}

/// Bytes as numbers around 0, and back.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn turned(a: V) -> V {
    _mm_xor_si128(a, _mm_set1_epi8(-128))
}

/// Whether any bit is set.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn any(a: V) -> bool {
    _mm_testz_si128(a, a) == 0
}

/// The sums of signed bytes, held to their range.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn signed_plus(a: V, b: V) -> V {
    _mm_adds_epi8(a, b)
}

/// The differences of signed bytes, held to their range.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn signed_minus(a: V, b: V) -> V {
    _mm_subs_epi8(a, b)
}

/// Each signed byte shifted right by 3.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn signed_eighth(a: V) -> V {
    let sign = _mm_set1_epi8(0x10);
    let low = _mm_and_si128(_mm_srli_epi16::<3>(a), _mm_set1_epi8(0x1F));
    _mm_sub_epi8(_mm_xor_si128(low, sign), sign)
}

/// Each signed byte, 1 added, shifted right by 1.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn signed_half_up(a: V) -> V {
    turned(_mm_avg_epu8(turned(a), _mm_set1_epi8(-128)))
}

/// Signed bytes as numbers of 16 bits: the first eight, then the others.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn widened(a: V) -> [W; 2] {
    [
        _mm_cvtepi8_epi16(a),
        _mm_cvtepi8_epi16(_mm_srli_si128::<8>(a)),
    ]
}

/// Numbers as signed bytes, held to their range.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn narrowed([a, b]: [W; 2]) -> V {
    _mm_packs_epi16(a, b)
}

/// Weights for pairs of bytes: `x`, and `y` added or, if `LESS`, taken off. Neither is below 0 or past
/// 127.
#[derive(Clone, Copy)]
pub(super) struct Pair(W);

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn pair<const LESS: bool>(x: i16, y: i16) -> Pair {
    let y = if LESS { -y } else { y };
    Pair(_mm_set1_epi16(x | (y << 8)))
}

/// The first eight bytes of `a` times the first weight, with those of `b` times the second added or
/// taken off: the results fit 16 bits.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn weighed<const LESS: bool>(a: V, b: V, by: Pair) -> W {
    _mm_maddubs_epi16(_mm_unpacklo_epi8(a, b), by.0)
}

/// The same of the last eight.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn weighed_high<const LESS: bool>(a: V, b: V, by: Pair) -> W {
    _mm_maddubs_epi16(_mm_unpackhi_epi8(a, b), by.0)
}

/// The numbers shifted right by 7 as bytes, held to their range.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn scaled_down([a, b]: [W; 2]) -> V {
    _mm_packus_epi16(_mm_srai_epi16::<7>(a), _mm_srai_epi16::<7>(b))
}

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn words(v: i16) -> W {
    _mm_set1_epi16(v)
}

/// Four numbers and four more.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn load_fours(low: &[i16; 4], high: &[i16; 4]) -> W {
    // SAFETY: each array has the 8 bytes read, and the loads need no alignment.
    unsafe {
        let low = _mm_loadl_epi64(low.as_ptr().cast());
        _mm_unpacklo_epi64(low, _mm_loadl_epi64(high.as_ptr().cast()))
    }
}

/// The sums, wrapping.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn plus(a: W, b: W) -> W {
    _mm_add_epi16(a, b)
}

/// The differences, wrapping.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn minus(a: W, b: W) -> W {
    _mm_sub_epi16(a, b)
}

/// The sums, held to 16 bits.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn plus_held(a: W, b: W) -> W {
    _mm_adds_epi16(a, b)
}

/// The products with `by`, wrapping.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn times(a: W, by: i16) -> W {
    _mm_mullo_epi16(a, _mm_set1_epi16(by))
}

/// The upper 16 bits of the products with `by`.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn times_high(a: W, by: i16) -> W {
    _mm_mulhi_epi16(a, _mm_set1_epi16(by))
}

/// Each shifted right by 3, and by 7.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn eighth(a: W) -> W {
    _mm_srai_epi16::<3>(a)
}

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn shifted_7(a: W) -> W {
    _mm_srai_epi16::<7>(a)
}

/// The numbers of the two by turns, one, two or four at a time: those of their first halves, then
/// of their second.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn mixed_ones(a: W, b: W) -> [W; 2] {
    [_mm_unpacklo_epi16(a, b), _mm_unpackhi_epi16(a, b)]
}

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn mixed_twos(a: W, b: W) -> [W; 2] {
    [_mm_unpacklo_epi32(a, b), _mm_unpackhi_epi32(a, b)]
}

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn mixed_fours(a: W, b: W) -> [W; 2] {
    [_mm_unpacklo_epi64(a, b), _mm_unpackhi_epi64(a, b)]
}

/// The first eight bytes with a number added to each, held to a byte's range; twice.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn added(a: V, b: W) -> V {
    let sum = _mm_adds_epi16(_mm_cvtepu8_epi16(a), b);
    _mm_packus_epi16(sum, sum)
}
