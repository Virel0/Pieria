//! What the look ahead asks of blocks of 8x8 bytes, with SSE4.1.

use std::arch::x86_64::{
    __m128i, _mm_add_epi16, _mm_add_epi32, _mm_add_epi64, _mm_avg_epu16, _mm_castpd_si128,
    _mm_castsi128_pd, _mm_cvtepu8_epi16, _mm_cvtsi128_si32, _mm_loadh_pd, _mm_loadl_epi64,
    _mm_madd_epi16, _mm_sad_epu8, _mm_set1_epi16, _mm_setzero_si128, _mm_srli_epi16, _mm_sub_epi16,
    _mm_unpackhi_epi8, _mm_unpackhi_epi64, _mm_unpacklo_epi8,
};

use super::total;
use crate::pixels::Lines;
use crate::simd::rows::Rows;

/// Eight lines of eight bytes, two to a register; nothing if they aren't all there.
#[inline]
#[target_feature(enable = "sse4.1")]
fn rows(from: Lines<'_, u8>) -> Option<[__m128i; 4]> {
    let rows = Rows::<_, 8, 8>::of(from, [0; 2])?;
    let two = |k: usize| {
        let (upper, lower) = (rows.row(2 * k), rows.row(2 * k + 1));
        // SAFETY: the arrays hold the 8 bytes read each.
        unsafe {
            let upper = _mm_loadl_epi64(upper.as_ptr().cast());
            _mm_castpd_si128(_mm_loadh_pd(_mm_castsi128_pd(upper), lower.as_ptr().cast()))
        }
    };
    Some([two(0), two(1), two(2), two(3)])
}

/// The two halves of `v` added up, which fit 32 bits.
#[inline]
#[target_feature(enable = "sse4.1")]
fn halves(v: __m128i) -> u32 {
    _mm_cvtsi128_si32(_mm_add_epi64(v, _mm_unpackhi_epi64(v, v))) as u32
}

/// [`crate::look::sad_twin`] on x86-64.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn sad8(a: Lines<'_, u8>, b: Lines<'_, u8>) -> u32 {
    let (Some(a), Some(b)) = (rows(a), rows(b)) else {
        return 0;
    };
    let mut sum = _mm_setzero_si128();
    for (a, b) in a.into_iter().zip(b) {
        sum = _mm_add_epi64(sum, _mm_sad_epu8(a, b));
    }
    halves(sum)
}

/// The squares of eight 16-bit differences, in four sums.
#[inline]
#[target_feature(enable = "sse4.1")]
fn squared(a: __m128i, b: __m128i) -> __m128i {
    let d = _mm_sub_epi16(a, b);
    _mm_madd_epi16(d, d)
}

/// The squares of the differences of the bytes of two blocks.
#[inline]
#[target_feature(enable = "sse4.1")]
fn squares(a: [__m128i; 4], b: [__m128i; 4]) -> u32 {
    let zero = _mm_setzero_si128();
    let mut sum = zero;
    for (a, b) in a.into_iter().zip(b) {
        let low = squared(_mm_unpacklo_epi8(a, zero), _mm_unpacklo_epi8(b, zero));
        let high = squared(_mm_unpackhi_epi8(a, zero), _mm_unpackhi_epi8(b, zero));
        sum = _mm_add_epi32(sum, _mm_add_epi32(low, high));
    }
    total(sum) as u32
}

/// [`crate::look::squares_twin`] on x86-64.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn squares8(a: Lines<'_, u8>, b: Lines<'_, u8>) -> u32 {
    match (rows(a), rows(b)) {
        (Some(a), Some(b)) => squares(a, b),
        _ => 0,
    }
}

/// [`crate::look::near_twin`] on x86-64.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn near8(block: Lines<'_, u8>, around: Lines<'_, u8>) -> [u32; 8] {
    let eight = |line: &[u8], x: usize| {
        let eight = line.get(x..).and_then(<[u8]>::first_chunk::<8>);
        eight.map_or(_mm_setzero_si128(), |v| {
            // SAFETY: the array holds the 8 bytes read.
            _mm_cvtepu8_epi16(unsafe { _mm_loadl_epi64(v.as_ptr().cast()) })
        })
    };
    let two = _mm_set1_epi16(2);
    let mut sums = [_mm_setzero_si128(); 8];
    let mut lines = around.iter();
    // Of a line its middle samples, their means with those to the left and to the right, and
    // the same two's sums.
    let mut next = || {
        let line = lines.next().unwrap_or_default();
        let [left, middle, right] = [eight(line, 0), eight(line, 1), eight(line, 2)];
        let means = [_mm_avg_epu16(left, middle), _mm_avg_epu16(middle, right)];
        let both = [_mm_add_epi16(left, middle), _mm_add_epi16(middle, right)];
        (middle, means, both)
    };
    let (mut above, mut here) = (next(), next());
    for line in block.iter().take(8) {
        let below = next();
        let v = eight(line, 0);
        let four = |a, b| _mm_srli_epi16::<2>(_mm_add_epi16(_mm_add_epi16(a, b), two));
        let means = [
            _mm_avg_epu16(above.0, here.0),
            here.1[0],
            here.1[1],
            _mm_avg_epu16(here.0, below.0),
            four(above.2[0], here.2[0]),
            four(above.2[1], here.2[1]),
            four(here.2[0], below.2[0]),
            four(here.2[1], below.2[1]),
        ];
        for (sum, mean) in sums.iter_mut().zip(means) {
            *sum = _mm_add_epi32(*sum, squared(v, mean));
        }
        (above, here) = (here, below);
    }
    sums.map(|sum| total(sum) as u32)
}

/// [`crate::look::spread_twin`] on x86-64.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn spread8(block: Lines<'_, u8>) -> [u32; 2] {
    let Some(rows) = rows(block) else {
        return [0; 2];
    };
    let zero = _mm_setzero_si128();
    let (mut sum, mut squares) = (zero, zero);
    for v in rows {
        sum = _mm_add_epi64(sum, _mm_sad_epu8(v, zero));
        let (low, high) = (_mm_unpacklo_epi8(v, zero), _mm_unpackhi_epi8(v, zero));
        let both = _mm_add_epi32(squared(low, zero), squared(high, zero));
        squares = _mm_add_epi32(squares, both);
    }
    [halves(sum), total(squares) as u32]
}
