//! The CDEF filter of bytes with AVX2: [`super::block`] with four rows of the block in a
//! register of thirty-two bytes, two to each half, and each tap's neighbours in another.

use std::arch::x86_64::{
    __m128i, __m256i, _mm_cvtsi32_si128, _mm256_add_epi8, _mm256_add_epi16, _mm256_and_si256,
    _mm256_castsi128_si256, _mm256_castsi256_si128, _mm256_cmpeq_epi8, _mm256_cvtepi8_epi16,
    _mm256_cvtepu8_epi16, _mm256_extracti128_si256, _mm256_inserti128_si256, _mm256_max_epu8,
    _mm256_min_epu8, _mm256_mullo_epi16, _mm256_packus_epi16, _mm256_permute4x64_epi64,
    _mm256_set1_epi8, _mm256_set1_epi16, _mm256_setzero_si256, _mm256_srai_epi16, _mm256_srl_epi16,
    _mm256_storeu_si256, _mm256_sub_epi8, _mm256_subs_epu8, _mm256_xor_si256,
};

use super::pair;
use crate::simd::cdef::Tap;
use crate::simd::cdef::bytes::{Block, N, filter_block_twin};
use crate::simd::held::Held;

/// A tap's rows, its strength in every lane, its shift, the bits a byte keeps after that
/// shift in every lane, and its weight less one.
type Made<'a> = (Held<'a, N, u8>, __m256i, __m128i, __m256i, usize);

/// Rows `i` to `i + 3` of `held` one after another.
#[inline]
#[target_feature(enable = "avx2")]
fn four(held: &Held<'_, N, u8>, i: usize) -> __m256i {
    let (low, high): (__m128i, __m128i) = (pair(held, i), pair(held, i + 2));
    _mm256_inserti128_si256::<1>(_mm256_castsi128_si256(low), high)
}

/// [`crate::simd::cdef::bytes::filter_block`] with AVX2, for taps the vector code takes
/// ([`crate::simd::cdef::bytes::narrow`]) and a window that holds their rows.
#[inline]
#[target_feature(enable = "avx2")]
pub(in crate::simd::x86) fn block(block: &Block<'_>, taps: &[Tap], out: &mut [[u8; N]; N]) {
    if sized(block, taps, out).is_none() {
        filter_block_twin(block, taps, out);
    }
}

/// The halves of thirty-two sums of 16 bits, those of the first two rows and of the last
/// two, rounded as the filter rounds a sample's sum and added to the samples `v`, held at
/// 0 to 255.
#[inline]
#[target_feature(enable = "avx2")]
fn filtered(v: __m256i, [first, last]: [__m256i; 2]) -> __m256i {
    let of = |sum: __m256i, v: __m256i| {
        // 8 + sum - (sum < 0): the shift gives -1 in a lane below zero.
        let rounded = _mm256_add_epi16(
            _mm256_add_epi16(sum, _mm256_set1_epi16(8)),
            _mm256_srai_epi16::<15>(sum),
        );
        _mm256_add_epi16(v, _mm256_srai_epi16::<4>(rounded))
    };
    let (upper, lower) = (
        _mm256_cvtepu8_epi16(_mm256_castsi256_si128(v)),
        _mm256_cvtepu8_epi16(_mm256_extracti128_si256::<1>(v)),
    );
    // Packed, each half of the register holds a row of the first two and one of the last
    // two: the quarters go back in the rows' order.
    let packed = _mm256_packus_epi16(of(first, upper), of(last, lower));
    _mm256_permute4x64_epi64::<0b11_01_10_00>(packed)
}

/// [`block`]; none, with nothing written, if the window doesn't hold a row of the taps
/// or there are more than twelve.
#[inline]
#[target_feature(enable = "avx2")]
fn sized(block: &Block<'_>, taps: &[Tap], out: &mut [[u8; N]; N]) -> Option<()> {
    let rows = |after: usize| Held::<N, u8>::new(block.window.get(after..)?, block.stride, N);
    let own = rows(block.own)?;
    let zero = _mm256_setzero_si256();
    let mut made: [Made<'_>; 12] = [(own, zero, _mm_cvtsi32_si128(0), zero, 0); 12];
    if taps.len() > made.len() {
        return None;
    }
    for (slot, &(after, weight, strength, adjust)) in made.iter_mut().zip(taps) {
        // Bytes are shifted as halves of 16-bit lanes: what comes in from the byte above
        // is masked off.
        let adjust = adjust.min(8);
        let kept = _mm256_set1_epi8((0xffu32 >> adjust) as u8 as i8);
        let weight = usize::try_from(weight - 1).ok().filter(|&w| w < 4)?;
        *slot = (
            rows(after)?,
            _mm256_set1_epi8(strength as u8 as i8),
            _mm_cvtsi32_si128(adjust as i32),
            kept,
            weight,
        );
    }
    for (i, lines) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let v = four(&own, 4 * i);
        let (mut min, mut max) = (v, v);
        // The shares of the taps of each weight, 1 to 4, each in a register of its own.
        let (mut one, mut two, mut three, mut four_fold) = (zero, zero, zero, zero);
        for (held, strength, shift, kept, weight) in made.iter().take(taps.len()) {
            let s = four(held, 4 * i);
            let (least, most) = (_mm256_min_epu8(s, v), _mm256_max_epu8(s, v));
            let size = _mm256_sub_epi8(most, least);
            let shifted = _mm256_and_si256(_mm256_srl_epi16(size, *shift), *kept);
            let magnitude = _mm256_min_epu8(_mm256_subs_epu8(*strength, shifted), size);
            // All ones where the neighbour is the smaller: the share's sign. Where the two
            // are the same the share is nothing either way.
            let below = _mm256_cmpeq_epi8(least, s);
            let signed = _mm256_sub_epi8(_mm256_xor_si256(magnitude, below), below);
            match *weight {
                0 => one = _mm256_add_epi8(one, signed),
                1 => two = _mm256_add_epi8(two, signed),
                2 => three = _mm256_add_epi8(three, signed),
                _ => four_fold = _mm256_add_epi8(four_fold, signed),
            }
            min = _mm256_min_epu8(min, s);
            max = _mm256_max_epu8(max, s);
        }
        let mut wide = [zero; 2];
        for (weight, sum) in (1i16..).zip([one, two, three, four_fold]) {
            let by = _mm256_set1_epi16(weight);
            let [first, last] = &mut wide;
            let upper = _mm256_cvtepi8_epi16(_mm256_castsi256_si128(sum));
            *first = _mm256_add_epi16(*first, _mm256_mullo_epi16(upper, by));
            let lower = _mm256_cvtepi8_epi16(_mm256_extracti128_si256::<1>(sum));
            *last = _mm256_add_epi16(*last, _mm256_mullo_epi16(lower, by));
        }
        let made = _mm256_min_epu8(_mm256_max_epu8(filtered(v, wide), min), max);
        let mut all = [0u8; 32];
        // SAFETY: the array holds the 32 bytes written.
        unsafe { _mm256_storeu_si256(all.as_mut_ptr().cast::<__m256i>(), made) };
        for (line, made) in lines.iter_mut().zip(all.as_chunks::<N>().0) {
            *line = *made;
        }
    }
    Some(())
}
