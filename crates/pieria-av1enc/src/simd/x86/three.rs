//! [`crate::simd::three`] with `PSADBW`: sixteen bytes at a time with SSE4.1 (its SSE2 part),
//! and thirty-two with AVX2 for the blocks that wide.

use std::arch::x86_64::{
    __m128i, __m256i, _mm_add_epi64, _mm_avg_epu8, _mm_cvtsi128_si64, _mm_loadl_epi64,
    _mm_loadu_si128, _mm_sad_epu8, _mm_setzero_si128, _mm_unpackhi_epi64, _mm256_add_epi64,
    _mm256_avg_epu8, _mm256_castsi256_si128, _mm256_extracti128_si256, _mm256_loadu_si256,
    _mm256_sad_epu8, _mm256_setzero_si256,
};

use crate::simd::three::Rows;

/// The three sums of `rows`, whose blocks are 8 or a multiple of 16 bytes wide, 64 at most.
#[inline]
pub(in crate::simd) fn three<const N: usize>(rows: &Rows<'_, N>) -> [u64; 3] {
    if N >= 32 && super::wide() {
        return checked_wide!(widely(rows));
    }
    checked!(narrowly(rows))
}

/// Eight bytes of `v` from `at` on in the low half of a register, or sixteen where a row
/// has as many.
#[inline]
#[target_feature(enable = "sse4.1")]
fn load<const N: usize>(v: &[u8; N], at: usize) -> __m128i {
    if let (8, Some(v)) = (N, v.first_chunk::<8>()) {
        // SAFETY: the array holds the 8 bytes read, at any alignment.
        return unsafe { _mm_loadl_epi64(v.as_ptr().cast()) };
    }
    match v.as_chunks::<16>().0.get(at) {
        // SAFETY: the array holds the 16 bytes read, at any alignment.
        Some(v) => unsafe { _mm_loadu_si128(v.as_ptr().cast()) },
        None => _mm_setzero_si128(),
    }
}

/// [`three`] sixteen bytes at a time.
#[target_feature(enable = "sse4.1")]
fn narrowly<const N: usize>((block, [first, second]): &Rows<'_, N>) -> [u64; 3] {
    let mut sums = [_mm_setzero_si128(); 3];
    for i in 0..N {
        let s = block.row(i);
        let ([a, b], [c, d]) = (
            first.each_ref().map(|side| side.row(i)),
            second.each_ref().map(|side| side.row(i)),
        );
        for k in 0..N.div_ceil(16) {
            let one = _mm_avg_epu8(load(a, k), load(b, k));
            let other = _mm_avg_epu8(load(c, k), load(d, k));
            let s = load(s, k);
            let [x, y, z] = &mut sums;
            *x = _mm_add_epi64(*x, _mm_sad_epu8(s, one));
            *y = _mm_add_epi64(*y, _mm_sad_epu8(s, other));
            *z = _mm_add_epi64(*z, _mm_sad_epu8(s, _mm_avg_epu8(one, other)));
        }
    }
    sums.map(|v| _mm_cvtsi128_si64(_mm_add_epi64(v, _mm_unpackhi_epi64(v, v))) as u64)
}

/// Thirty-two bytes of `v`, the `at`th of as many.
#[inline]
#[target_feature(enable = "avx2")]
fn load_wide<const N: usize>(v: &[u8; N], at: usize) -> __m256i {
    match v.as_chunks::<32>().0.get(at) {
        // SAFETY: the array holds the 32 bytes read, at any alignment.
        Some(v) => unsafe { _mm256_loadu_si256(v.as_ptr().cast()) },
        None => _mm256_setzero_si256(),
    }
}

/// [`three`] thirty-two bytes at a time, for blocks of 32 or 64.
#[target_feature(enable = "avx2")]
fn widely<const N: usize>((block, [first, second]): &Rows<'_, N>) -> [u64; 3] {
    let mut sums = [_mm256_setzero_si256(); 3];
    for i in 0..N {
        let s = block.row(i);
        let ([a, b], [c, d]) = (
            first.each_ref().map(|side| side.row(i)),
            second.each_ref().map(|side| side.row(i)),
        );
        for k in 0..N / 32 {
            let one = _mm256_avg_epu8(load_wide(a, k), load_wide(b, k));
            let other = _mm256_avg_epu8(load_wide(c, k), load_wide(d, k));
            let s = load_wide(s, k);
            let [x, y, z] = &mut sums;
            *x = _mm256_add_epi64(*x, _mm256_sad_epu8(s, one));
            *y = _mm256_add_epi64(*y, _mm256_sad_epu8(s, other));
            *z = _mm256_add_epi64(*z, _mm256_sad_epu8(s, _mm256_avg_epu8(one, other)));
        }
    }
    sums.map(|v| {
        let v = _mm_add_epi64(_mm256_castsi256_si128(v), _mm256_extracti128_si256::<1>(v));
        _mm_cvtsi128_si64(_mm_add_epi64(v, _mm_unpackhi_epi64(v, v))) as u64
    })
}
