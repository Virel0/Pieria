//! The instructions the kernels are written over, as SSE4.1 has them.

use std::arch::x86_64::*;

/// Sixteen bytes.
pub(super) type V = __m128i;
/// Eight numbers of 16 bits.
pub(super) type W = __m128i;
/// Four numbers of 32 bits.
pub(super) type D = __m128i;

/// Whether the processor has the instructions.
#[inline(always)]
pub(super) fn has_vectors() -> bool {
    std::arch::is_x86_feature_detected!("sse4.1")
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

/// Bytes as numbers of 16 bits, and back.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn as_words(a: V) -> W {
    a
}

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn as_bytes(a: W) -> V {
    a
}

/// The bytes of the first half and those of the second by turns.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn halves_mixed(a: V) -> V {
    _mm_unpacklo_epi8(a, _mm_srli_si128::<8>(a))
}

/// The first eight bytes as numbers.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn wide(a: V) -> W {
    _mm_cvtepu8_epi16(a)
}

/// The last eight.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn wide_high(a: V) -> W {
    _mm_unpackhi_epi8(a, _mm_setzero_si128())
}

/// The averages of bytes, rounded up.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn averages(a: V, b: V) -> V {
    _mm_avg_epu8(a, b)
}

/// Weights for pairs of bytes, neither below 0 or past 127.
#[derive(Clone, Copy)]
pub(super) struct Pair(W);

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn pair(x: i16, y: i16) -> Pair {
    Pair(_mm_set1_epi16(x | (y << 8)))
}

/// The first eight bytes of `a` times the first weight and those of `b` times the second: the
/// sums fit 16 bits.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn weighed(a: V, b: V, by: Pair) -> W {
    _mm_maddubs_epi16(_mm_unpacklo_epi8(a, b), by.0)
}

/// The same of the last eight.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn weighed_high(a: V, b: V, by: Pair) -> W {
    _mm_maddubs_epi16(_mm_unpackhi_epi8(a, b), by.0)
}

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn words(v: i16) -> W {
    _mm_set1_epi16(v)
}

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn load_words(from: &[i16; 8]) -> W {
    // SAFETY: the array has the 16 bytes read, and the load needs no alignment.
    unsafe { _mm_loadu_si128(from.as_ptr().cast()) }
}

/// Four numbers, and zeros after them.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn load_four(from: &[i16; 4]) -> W {
    // SAFETY: the array has the 8 bytes read, and the load needs no alignment.
    unsafe { _mm_loadl_epi64(from.as_ptr().cast()) }
}

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn store_words(to: &mut [i16; 8], v: W) {
    // SAFETY: the array has the 16 bytes written, and the store needs no alignment.
    unsafe { _mm_storeu_si128(to.as_mut_ptr().cast(), v) }
}

/// The first four numbers.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn store_four(to: &mut [i16; 4], v: W) {
    // SAFETY: the array has the 8 bytes written, and the store needs no alignment.
    unsafe { _mm_storel_epi64(to.as_mut_ptr().cast(), v) }
}

/// The sums, wrapping.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn plus(a: W, b: W) -> W {
    _mm_add_epi16(a, b)
}

/// The sums, held to 16 bits.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn plus_held(a: W, b: W) -> W {
    _mm_adds_epi16(a, b)
}

/// The differences, wrapping.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn minus(a: W, b: W) -> W {
    _mm_sub_epi16(a, b)
}

/// The products with `by`, wrapping.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn times(a: W, by: i16) -> W {
    _mm_mullo_epi16(a, _mm_set1_epi16(by))
}

/// Each without its sign.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn sizes(a: W) -> W {
    _mm_abs_epi16(a)
}

/// The smaller of each two.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn least(a: W, b: W) -> W {
    _mm_min_epi16(a, b)
}

/// All ones where a number of `a` is above `b`'s.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn above(a: W, b: W) -> W {
    _mm_cmpgt_epi16(a, b)
}

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn and(a: W, b: W) -> W {
    _mm_and_si128(a, b)
}

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn or(a: W, b: W) -> W {
    _mm_or_si128(a, b)
}

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn xor(a: W, b: W) -> W {
    _mm_xor_si128(a, b)
}

/// Whether any bit is set.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn any(a: W) -> bool {
    _mm_testz_si128(a, a) == 0
}

/// Each shifted right by `N`, its sign kept.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn shifted<const N: i32>(a: W) -> W {
    _mm_srai_epi16::<N>(a)
}

/// A shift known only when it runs.
#[derive(Clone, Copy)]
pub(super) struct Shift(__m128i);

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn shift(by: i16) -> Shift {
    Shift(_mm_cvtsi32_si128(i32::from(by)))
}

/// Each shifted right, its sign kept.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn shifted_by(a: W, by: Shift) -> W {
    _mm_sra_epi16(a, by.0)
}

/// The third number of each four, four times.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn thirds(a: W) -> W {
    _mm_shufflehi_epi16::<0xAA>(_mm_shufflelo_epi16::<0xAA>(a))
}

/// The numbers from byte `B` of `a` on, and then the first of `b`.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn from_byte<const B: i32>(a: W, b: W) -> W {
    _mm_alignr_epi8::<B>(b, a)
}

/// Numbers as bytes, held to their range.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn held(a: W, b: W) -> V {
    _mm_packus_epi16(a, b)
}

/// Numbers, 128 added to each, as bytes, held to their range.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn held_around(a: W, b: W) -> V {
    _mm_xor_si128(_mm_packs_epi16(a, b), _mm_set1_epi8(-128))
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

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn doubles(v: i32) -> D {
    _mm_set1_epi32(v)
}

/// The first four numbers of `a` times `x` and those of `b` times `y`, added.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn products(a: W, b: W, x: i16, y: i16) -> D {
    let by = _mm_unpacklo_epi16(_mm_set1_epi16(x), _mm_set1_epi16(y));
    _mm_madd_epi16(_mm_unpacklo_epi16(a, b), by)
}

/// The same of the last four.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn products_high(a: W, b: W, x: i16, y: i16) -> D {
    let by = _mm_unpacklo_epi16(_mm_set1_epi16(x), _mm_set1_epi16(y));
    _mm_madd_epi16(_mm_unpackhi_epi16(a, b), by)
}

/// The sums and the differences of numbers of 32 bits.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn added(a: D, b: D) -> D {
    _mm_add_epi32(a, b)
}

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn taken(a: D, b: D) -> D {
    _mm_sub_epi32(a, b)
}

/// Each shifted right by 3, the lowest 16 bits kept.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn eighths(a: D, b: D) -> W {
    // The 16 bits wanted go to the top and come back with their sign, so that none is held.
    let kept = |v| _mm_srai_epi32::<16>(_mm_slli_epi32::<13>(v));
    _mm_packs_epi32(kept(a), kept(b))
}

/// Each shifted right by 7: the results fit 16 bits.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn shifted_7(a: D, b: D) -> W {
    _mm_packs_epi32(_mm_srai_epi32::<7>(a), _mm_srai_epi32::<7>(b))
}
