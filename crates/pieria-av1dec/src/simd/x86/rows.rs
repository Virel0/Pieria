//! The passes of the Wiener filter with SSE4.1 (its SSE2 part), eight numbers at a time.

use std::arch::x86_64::{
    _mm_add_epi32, _mm_cvtsi32_si128, _mm_madd_epi16, _mm_max_epi16, _mm_min_epi16,
    _mm_packs_epi32, _mm_set1_epi16, _mm_set1_epi32, _mm_setzero_si128, _mm_sra_epi32,
    _mm_unpackhi_epi16, _mm_unpacklo_epi16,
};

use super::super::interp::Word;
use super::super::rows::Wiener;
use super::{load_words, store_some};

/// [`super::super::rows::seven_taps`].
#[target_feature(enable = "sse4.1")]
pub(in super::super) fn seven_taps<T: Word>(lines: [&[T]; 7], by: Wiener, out: &mut [i16]) {
    let [a, b, c, d] = by.taps;
    let two = |a: i16, b: i16| _mm_set1_epi32(i32::from(a as u16) | i32::from(b) << 16);
    // The seven lines, and one of zeros, by twos.
    let taps = [two(a, b), two(c, d), two(c, b), two(a, 0)];
    let round = _mm_set1_epi32((1 << by.shift) >> 1);
    let shift = _mm_cvtsi32_si128(by.shift as i32);
    let (low, high) = (_mm_set1_epi16(by.low), _mm_set1_epi16(by.high));
    for (x, out) in out.chunks_mut(8).enumerate() {
        let [s0, s1, s2, s3, s4, s5, s6] =
            lines.map(|line| load_words(line.get(x * 8..).unwrap_or_default()));
        let pairs = [(s0, s1), (s2, s3), (s4, s5), (s6, _mm_setzero_si128())];
        let (mut left, mut right) = (round, round);
        for ((s, t), taps) in pairs.into_iter().zip(taps) {
            left = _mm_add_epi32(left, _mm_madd_epi16(_mm_unpacklo_epi16(s, t), taps));
            right = _mm_add_epi32(right, _mm_madd_epi16(_mm_unpackhi_epi16(s, t), taps));
        }
        let sums = _mm_packs_epi32(_mm_sra_epi32(left, shift), _mm_sra_epi32(right, shift));
        store_some(out, _mm_max_epi16(_mm_min_epi16(sums, high), low));
    }
}
