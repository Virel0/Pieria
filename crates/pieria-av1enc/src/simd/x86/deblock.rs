//! The deblocking filter's eight lines at once with SSE4.1, its SSE2 part
//! ([`crate::simd::deblock`]).

use std::arch::x86_64::{
    __m128i, _mm_add_epi16, _mm_and_si128, _mm_andnot_si128, _mm_cmpeq_epi16, _mm_cmpgt_epi16,
    _mm_loadu_si128, _mm_max_epi16, _mm_min_epi16, _mm_movemask_epi8, _mm_or_si128, _mm_set1_epi16,
    _mm_srai_epi16, _mm_storeu_si128, _mm_sub_epi16, _mm_unpackhi_epi16, _mm_unpackhi_epi32,
    _mm_unpackhi_epi64, _mm_unpacklo_epi16, _mm_unpacklo_epi32, _mm_unpacklo_epi64,
};

/// Eight lines' values.
type V = __m128i;

#[inline]
#[target_feature(enable = "sse4.1")]
fn splat(value: i16) -> V {
    _mm_set1_epi16(value)
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn load(samples: &[u16; 8]) -> V {
    // SAFETY: the array holds the 16 bytes read, at any alignment.
    unsafe { _mm_loadu_si128(samples.as_ptr().cast()) }
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn store(v: V, samples: &mut [u16; 8]) {
    // SAFETY: the array holds the 16 bytes written, at any alignment.
    unsafe { _mm_storeu_si128(samples.as_mut_ptr().cast(), v) }
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn add(a: V, b: V) -> V {
    _mm_add_epi16(a, b)
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn sub(a: V, b: V) -> V {
    _mm_sub_epi16(a, b)
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn min(a: V, b: V) -> V {
    _mm_min_epi16(a, b)
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn max(a: V, b: V) -> V {
    _mm_max_epi16(a, b)
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn and(a: V, b: V) -> V {
    _mm_and_si128(a, b)
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn or(a: V, b: V) -> V {
    _mm_or_si128(a, b)
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn not(a: V) -> V {
    _mm_andnot_si128(a, _mm_cmpeq_epi16(a, a))
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn apart(a: V, b: V) -> V {
    _mm_max_epi16(_mm_sub_epi16(a, b), _mm_sub_epi16(b, a))
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn above(a: V, b: V) -> V {
    _mm_cmpgt_epi16(a, b)
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn pick(mask: V, then: V, other: V) -> V {
    _mm_or_si128(_mm_and_si128(mask, then), _mm_andnot_si128(mask, other))
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn shr<const N: i32>(a: V) -> V {
    _mm_srai_epi16::<N>(a)
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn any(a: V) -> bool {
    _mm_movemask_epi8(a) != 0
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn zip16(a: V, b: V) -> (V, V) {
    (_mm_unpacklo_epi16(a, b), _mm_unpackhi_epi16(a, b))
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn zip32(a: V, b: V) -> (V, V) {
    (_mm_unpacklo_epi32(a, b), _mm_unpackhi_epi32(a, b))
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn zip64(a: V, b: V) -> (V, V) {
    (_mm_unpacklo_epi64(a, b), _mm_unpackhi_epi64(a, b))
}

crate::simd::deblock::kernel!("sse4.1");

/// [`crate::simd::deblock::filter`] on x86-64.
pub(in crate::simd) fn deblock_eight(
    e: &mut crate::simd::deblock::Eight<'_>,
    limits: [i16; 3],
    depth: u8,
) -> bool {
    // SAFETY: `crate::simd` calls this only when matching a `Level` of SSE4.1, which only
    // `level` and `levels` there make, after `is_x86_feature_detected!("sse4.1")` said the
    // processor has it; the function called needs nothing else.
    unsafe { deblock_eight_inner(e, limits, depth) }
}
