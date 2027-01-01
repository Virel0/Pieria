//! The CDEF filter of bytes with SSE4.1: two rows of the block in a register of sixteen
//! bytes and each tap's neighbours in another, the rows found through one check a tap
//! ([`Held`]); a neighbour's share stays a byte, and those of one weight add up in bytes
//! with a sign, widened once for the two rows, times the weight.

use std::arch::x86_64::{
    __m128i, _mm_add_epi8, _mm_add_epi16, _mm_and_si128, _mm_cmpeq_epi8, _mm_cvtepi8_epi16,
    _mm_cvtepu8_epi16, _mm_cvtsi32_si128, _mm_loadl_epi64, _mm_max_epu8, _mm_min_epu8,
    _mm_mullo_epi16, _mm_packus_epi16, _mm_set1_epi8, _mm_set1_epi16, _mm_setzero_si128,
    _mm_srai_epi16, _mm_srl_epi16, _mm_srli_si128, _mm_storeu_si128, _mm_sub_epi8, _mm_subs_epu8,
    _mm_unpacklo_epi64, _mm_xor_si128,
};

use crate::simd::cdef::Tap;
use crate::simd::cdef::bytes::{Block, N, filter_block_twin};
use crate::simd::held::Held;

pub(super) mod wide;

/// A tap's rows, its strength in every lane, its shift, the bits a byte keeps after that
/// shift in every lane, and its weight less one.
type Made<'a> = (Held<'a, N, u8>, __m128i, __m128i, __m128i, usize);

/// Rows `i` and `i + 1` of `held` side by side.
#[inline]
#[target_feature(enable = "sse4.1")]
fn pair(held: &Held<'_, N, u8>, i: usize) -> __m128i {
    // SAFETY: each array holds the 8 bytes read.
    unsafe {
        _mm_unpacklo_epi64(
            _mm_loadl_epi64(held.row(i).as_ptr().cast::<__m128i>()),
            _mm_loadl_epi64(held.row(i + 1).as_ptr().cast::<__m128i>()),
        )
    }
}

/// [`crate::simd::cdef::bytes::filter_block`] with SSE4.1, for taps the vector code takes
/// ([`crate::simd::cdef::bytes::narrow`]) and a window that holds their rows.
#[target_feature(enable = "sse4.1")]
pub(super) fn block(block: &Block<'_>, taps: &[Tap], out: &mut [[u8; N]; N]) {
    if sized(block, taps, out).is_none() {
        filter_block_twin(block, taps, out);
    }
}

/// The halves of sixteen sums of 16 bits rounded as the filter rounds a sample's sum and
/// added to the samples `v`, held at 0 to 255.
#[inline]
#[target_feature(enable = "sse4.1")]
fn filtered(v: __m128i, [low, high]: [__m128i; 2]) -> __m128i {
    let of = |sum: __m128i, v: __m128i| {
        // 8 + sum - (sum < 0): the shift gives -1 in a lane below zero.
        let rounded = _mm_add_epi16(
            _mm_add_epi16(sum, _mm_set1_epi16(8)),
            _mm_srai_epi16::<15>(sum),
        );
        _mm_add_epi16(v, _mm_srai_epi16::<4>(rounded))
    };
    let (first, second) = (
        _mm_cvtepu8_epi16(v),
        _mm_cvtepu8_epi16(_mm_srli_si128::<8>(v)),
    );
    _mm_packus_epi16(of(low, first), of(high, second))
}

/// [`block`]; none, with nothing written, if the window doesn't hold a row of the taps
/// or there are more than twelve.
#[inline]
#[target_feature(enable = "sse4.1")]
fn sized(block: &Block<'_>, taps: &[Tap], out: &mut [[u8; N]; N]) -> Option<()> {
    let rows = |after: usize| Held::<N, u8>::new(block.window.get(after..)?, block.stride, N);
    let own = rows(block.own)?;
    let zero = _mm_setzero_si128();
    let mut made: [Made<'_>; 12] = [(own, zero, zero, zero, 0); 12];
    if taps.len() > made.len() {
        return None;
    }
    for (slot, &(after, weight, strength, adjust)) in made.iter_mut().zip(taps) {
        // Bytes are shifted as halves of 16-bit lanes: what comes in from the byte above
        // is masked off.
        let adjust = adjust.min(8);
        let kept = _mm_set1_epi8((0xffu32 >> adjust) as u8 as i8);
        let weight = usize::try_from(weight - 1).ok().filter(|&w| w < 4)?;
        *slot = (
            rows(after)?,
            _mm_set1_epi8(strength as u8 as i8),
            _mm_cvtsi32_si128(adjust as i32),
            kept,
            weight,
        );
    }
    for (i, lines) in out.as_chunks_mut::<2>().0.iter_mut().enumerate() {
        let v = pair(&own, 2 * i);
        let (mut min, mut max) = (v, v);
        // The shares of the taps of each weight, 1 to 4, each in a register of its own.
        let (mut one, mut two, mut three, mut four) = (zero, zero, zero, zero);
        for (held, strength, shift, kept, weight) in made.iter().take(taps.len()) {
            let s = pair(held, 2 * i);
            let (least, most) = (_mm_min_epu8(s, v), _mm_max_epu8(s, v));
            let size = _mm_sub_epi8(most, least);
            let shifted = _mm_and_si128(_mm_srl_epi16(size, *shift), *kept);
            let magnitude = _mm_min_epu8(_mm_subs_epu8(*strength, shifted), size);
            // All ones where the neighbour is the smaller: the share's sign. Where the two
            // are the same the share is nothing either way.
            let below = _mm_cmpeq_epi8(least, s);
            let signed = _mm_sub_epi8(_mm_xor_si128(magnitude, below), below);
            match *weight {
                0 => one = _mm_add_epi8(one, signed),
                1 => two = _mm_add_epi8(two, signed),
                2 => three = _mm_add_epi8(three, signed),
                _ => four = _mm_add_epi8(four, signed),
            }
            min = _mm_min_epu8(min, s);
            max = _mm_max_epu8(max, s);
        }
        let mut wide = [zero; 2];
        for (weight, sum) in (1i16..).zip([one, two, three, four]) {
            let by = _mm_set1_epi16(weight);
            let [low, high] = &mut wide;
            *low = _mm_add_epi16(*low, _mm_mullo_epi16(_mm_cvtepi8_epi16(sum), by));
            let upper = _mm_cvtepi8_epi16(_mm_srli_si128::<8>(sum));
            *high = _mm_add_epi16(*high, _mm_mullo_epi16(upper, by));
        }
        let made = _mm_min_epu8(_mm_max_epu8(filtered(v, wide), min), max);
        let mut both = [0u8; 16];
        // SAFETY: the array holds the 16 bytes written.
        unsafe { _mm_storeu_si128(both.as_mut_ptr().cast::<__m128i>(), made) };
        let (first, second) = both.split_at(N);
        let [a, b] = lines;
        a.copy_from_slice(first);
        b.copy_from_slice(second);
    }
    Some(())
}
