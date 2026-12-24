//! The interpolation filters with SSE4.1 (its SSSE3 part), eight samples at a time.

use std::arch::x86_64::{
    __m128i, _mm_add_epi16, _mm_add_epi32, _mm_cvtsi32_si128, _mm_loadu_si128, _mm_madd_epi16,
    _mm_maddubs_epi16, _mm_packs_epi32, _mm_set1_epi16, _mm_set1_epi32, _mm_setzero_si128,
    _mm_sra_epi16, _mm_sra_epi32, _mm_srli_si128, _mm_sub_epi16, _mm_unpackhi_epi16,
    _mm_unpacklo_epi8, _mm_unpacklo_epi16,
};
use std::array::from_fn;

use super::super::interp::{Last, Shape, Word};
use super::{first, load_words, store_some};

/// Sixteen bytes in a register.
#[inline]
#[target_feature(enable = "sse4.1")]
fn load_bytes(from: &[u8]) -> __m128i {
    let from: [u8; 16] = first(from);
    // SAFETY: the array holds the 16 bytes read, and the load needs no alignment.
    unsafe { _mm_loadu_si128(from.as_ptr().cast()) }
}

/// The taps from `FIRST` on in pairs, divided by `1 << HALF`: tap `2 k` and the one after it.
#[inline(always)]
fn pairs<const FIRST: usize, const HALF: u32>(taps: &[i16; 8]) -> [[i16; 2]; 4] {
    from_fn(|k| from_fn(|i| crate::util::at(taps, FIRST + 2 * k + i) >> HALF))
}

/// [`super::super::interp::Source::filter`] from samples of 8 bits.
#[target_feature(enable = "sse4.1")]
pub(in super::super) fn bytes<const FIRST: usize, const N: usize>(
    data: &[u8],
    shape: Shape,
    taps: &[i16; 8],
    last: Last,
    out: &mut [i16],
) {
    let taps = pairs::<FIRST, 1>(taps)
        .map(|[a, b]| _mm_set1_epi16(i16::from_le_bytes([a as u8, b as u8])));
    let shift = last.shift - 1;
    let (round, bias) = (
        _mm_set1_epi16((1 << shift) >> 1),
        _mm_set1_epi16(last.bias as i16),
    );
    let shift = _mm_cvtsi32_si128(shift as i32);
    let start = data.get(FIRST * shape.step..).unwrap_or_default();
    for (y, out) in out.chunks_exact_mut(shape.w).enumerate() {
        let row = start.get(y * shape.stride..).unwrap_or_default();
        for (x, out) in out.chunks_mut(8).enumerate() {
            let from = |k: usize| row.get(x * 8 + k * shape.step..).unwrap_or_default();
            let mut sum = round;
            if shape.step == 1 {
                // The samples of the first tap and of the seven after, in one register.
                let mut line = load_bytes(from(0));
                for tap in taps.iter().take(N / 2) {
                    let both = _mm_unpacklo_epi8(line, _mm_srli_si128::<1>(line));
                    sum = _mm_add_epi16(sum, _mm_maddubs_epi16(both, *tap));
                    line = _mm_srli_si128::<2>(line);
                }
            } else {
                for (k, tap) in taps.iter().enumerate().take(N / 2) {
                    let (a, b) = (load_bytes(from(2 * k)), load_bytes(from(2 * k + 1)));
                    let both = _mm_unpacklo_epi8(a, b);
                    sum = _mm_add_epi16(sum, _mm_maddubs_epi16(both, *tap));
                }
            }
            store_some(out, _mm_sub_epi16(_mm_sra_epi16(sum, shift), bias));
        }
    }
}

/// [`super::super::interp::words`].
#[target_feature(enable = "sse4.1")]
pub(in super::super) fn words<T: Word, const FIRST: usize, const N: usize>(
    data: &[T],
    shape: Shape,
    taps: &[i16; 8],
    last: Last,
    out: &mut [i16],
) {
    let taps = pairs::<FIRST, 0>(taps)
        .map(|[a, b]| _mm_set1_epi32(i32::from(a as u16) | i32::from(b) << 16));
    let round = ((1 << last.shift) >> 1) - (last.bias << last.shift);
    let shift = _mm_cvtsi32_si128(last.shift as i32);
    let start = data.get(FIRST * shape.step..).unwrap_or_default();
    for (y, out) in out.chunks_exact_mut(shape.w).enumerate() {
        let row = start.get(y * shape.stride..).unwrap_or_default();
        for (x, out) in out.chunks_mut(8).enumerate() {
            let from = |k: usize| row.get(x * 8 + k * shape.step..).unwrap_or_default();
            let mut low = _mm_set1_epi32(round);
            let mut high = if out.len() > 4 {
                low
            } else {
                _mm_setzero_si128()
            };
            for (k, tap) in taps.iter().enumerate().take(N / 2) {
                let (a, b) = (load_words(from(2 * k)), load_words(from(2 * k + 1)));
                low = _mm_add_epi32(low, _mm_madd_epi16(_mm_unpacklo_epi16(a, b), *tap));
                if out.len() > 4 {
                    high = _mm_add_epi32(high, _mm_madd_epi16(_mm_unpackhi_epi16(a, b), *tap));
                }
            }
            let sums = _mm_packs_epi32(_mm_sra_epi32(low, shift), _mm_sra_epi32(high, shift));
            store_some(out, sums);
        }
    }
}
