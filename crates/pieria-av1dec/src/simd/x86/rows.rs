//! The passes of the Wiener filter with SSE4.1 (its SSE2 part), eight numbers at a time.

use std::arch::x86_64::{
    __m128i, _mm_add_epi16, _mm_add_epi32, _mm_cvtsi32_si128, _mm_loadu_si128, _mm_madd_epi16,
    _mm_max_epi16, _mm_min_epi16, _mm_packs_epi32, _mm_set1_epi16, _mm_set1_epi32, _mm_sra_epi32,
    _mm_sub_epi16, _mm_unpackhi_epi16, _mm_unpacklo_epi16,
};

use super::super::interp::Word;
use super::super::rows::Wiener;
use super::{load_words, store_some, store_words};

/// [`super::super::rows::seven_taps`].
#[target_feature(enable = "sse4.1")]
pub(in super::super) fn seven_taps<T: Word>(lines: [&[T]; 7], by: Wiener, out: &mut [i16]) {
    if by.bias == 0 {
        pass::<T, false>(lines, by, out);
    } else {
        pass::<T, true>(lines, by, out);
    }
}

/// [`seven_taps`], the bias taken off if `BIASED`. The lines either side of the middle one
/// are added first, two of them and two more, or two and the middle one, to a register.
#[inline]
#[target_feature(enable = "sse4.1")]
fn pass<T: Word, const BIASED: bool>(lines: [&[T]; 7], by: Wiener, out: &mut [i16]) {
    let [a, b, c, d] = by.taps;
    let two = |a: i16, b: i16| _mm_set1_epi32(i32::from(a as u16) | i32::from(b) << 16);
    let taps = [two(a, b), two(c, d)];
    // What the bias took from the sums comes back with the rounding.
    let back = i32::from(by.bias) * (i32::from(a) + i32::from(b) + i32::from(c));
    let round = _mm_set1_epi32(((1 << by.shift) >> 1) + back);
    let bias = _mm_set1_epi16(by.bias);
    let shift = _mm_cvtsi32_si128(by.shift as i32);
    let (low, high) = (_mm_set1_epi16(by.low), _mm_set1_epi16(by.high));
    let sums = |[s0, s1, s2, s3, s4, s5, s6]: [__m128i; 7]| {
        let both = |s, t| {
            if BIASED {
                _mm_add_epi16(_mm_sub_epi16(s, bias), t)
            } else {
                _mm_add_epi16(s, t)
            }
        };
        let pairs = [(both(s0, s6), both(s1, s5)), (both(s2, s4), s3)];
        let (mut left, mut right) = (round, round);
        for ((s, t), taps) in pairs.into_iter().zip(taps) {
            left = _mm_add_epi32(left, _mm_madd_epi16(_mm_unpacklo_epi16(s, t), taps));
            right = _mm_add_epi32(right, _mm_madd_epi16(_mm_unpackhi_epi16(s, t), taps));
        }
        let sums = _mm_packs_epi32(_mm_sra_epi32(left, shift), _mm_sra_epi32(right, shift));
        _mm_max_epi16(_mm_min_epi16(sums, high), low)
    };
    // The whole eights that every line has go by one count: asking each line at each eight
    // whether it reaches so far took as long as the sums.
    let (eights, _) = out.as_chunks_mut::<8>();
    let whole = lines.map(|line| line.as_chunks::<8>().0.get(..eights.len()));
    let mut done = 0;
    if let [
        Some(l0),
        Some(l1),
        Some(l2),
        Some(l3),
        Some(l4),
        Some(l5),
        Some(l6),
    ] = whole
    {
        let outer = l0.iter().zip(l1).zip(l2.iter().zip(l3));
        let inner = l4.iter().zip(l5).zip(l6);
        for (out, (((s0, s1), (s2, s3)), ((s4, s5), s6))) in eights.iter_mut().zip(outer.zip(inner))
        {
            let from = [s0, s1, s2, s3, s4, s5, s6].map(|s| load_eight(s));
            store_words(out, sums(from));
        }
        done = eights.len() * 8;
    }
    let rest = out.get_mut(done..).unwrap_or_default();
    for (x, out) in rest.chunks_mut(8).enumerate() {
        let from = lines.map(|line| load_words(line.get(done + x * 8..).unwrap_or_default()));
        store_some(out, sums(from));
    }
}

/// Eight 16-bit numbers in a register.
#[inline]
#[target_feature(enable = "sse4.1")]
fn load_eight<T: Word>(from: &[T; 8]) -> __m128i {
    const { assert!(size_of::<T>() == 2) };
    // SAFETY: the array holds eight numbers of two bytes (`Word` is `u16` or `i16`), the 16
    // bytes read, and the load needs no alignment.
    unsafe { _mm_loadu_si128(from.as_ptr().cast()) }
}
