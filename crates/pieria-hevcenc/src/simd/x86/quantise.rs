//! The quantiser and its way back with SSE4.1, eight numbers at a time.

use std::arch::x86_64::{
    __m128i, _mm_abs_epi16, _mm_add_epi32, _mm_adds_epu16, _mm_and_si128, _mm_andnot_si128,
    _mm_cmpeq_epi16, _mm_cvtsi32_si128, _mm_madd_epi16, _mm_mulhi_epu16, _mm_mullo_epi16,
    _mm_packs_epi32, _mm_set1_epi16, _mm_set1_epi32, _mm_setzero_si128, _mm_sign_epi16,
    _mm_sll_epi32, _mm_sra_epi32, _mm_srl_epi32, _mm_srli_epi32, _mm_subs_epu16, _mm_testz_si128,
    _mm_unpackhi_epi16, _mm_unpacklo_epi16,
};

use super::{load, store, total};
use crate::transform::{Scale, Step};

/// A quantiser's [`Step`] in registers.
pub(super) struct Rounding {
    /// The largest magnitude that comes to no level.
    under: __m128i,
    scale: __m128i,
    add: __m128i,
    by: __m128i,
}

impl Rounding {
    #[inline]
    #[target_feature(enable = "sse4.1")]
    pub(super) fn new(step: &Step) -> Self {
        Self {
            under: _mm_set1_epi16((step.least() - 1).min(0xFFFF) as i16),
            scale: _mm_set1_epi16(step.scale as i16),
            add: _mm_set1_epi32(step.add as i32),
            by: _mm_cvtsi32_si128(step.bits as i32),
        }
    }
}

/// The levels of eight coefficients.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn quantised(v: __m128i, rounding: &Rounding) -> __m128i {
    let magnitude = _mm_abs_epi16(v);
    let over = _mm_subs_epu16(magnitude, rounding.under);
    if _mm_testz_si128(over, over) != 0 {
        return over;
    }
    let low = _mm_mullo_epi16(magnitude, rounding.scale);
    let high = _mm_mulhi_epu16(magnitude, rounding.scale);
    let level = |product| _mm_srl_epi32(_mm_add_epi32(product, rounding.add), rounding.by);
    let levels = _mm_packs_epi32(
        level(_mm_unpacklo_epi16(low, high)),
        level(_mm_unpackhi_epi16(low, high)),
    );
    // A coefficient under the least stays none also where levels are the coefficients.
    let none = _mm_cmpeq_epi16(over, _mm_setzero_si128());
    _mm_andnot_si128(none, _mm_sign_epi16(levels, v))
}

/// The magnitudes of `line` added up, or some sum of 65,535 or more if they come to that.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn magnitudes(line: &[[i16; 8]]) -> u32 {
    let mut sum = _mm_setzero_si128();
    for eight in line {
        sum = _mm_adds_epu16(sum, _mm_abs_epi16(load(eight)));
    }
    let even = _mm_and_si128(sum, _mm_set1_epi32(0xFFFF));
    total(_mm_add_epi32(even, _mm_srli_epi32::<16>(sum))) as u32
}

/// [`crate::transform::Quantiser::scale_twin`] on x86-64, of whole eights.
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn scale(scale: &Scale, block: &mut [i16]) {
    let ones = _mm_set1_epi16(1);
    // The scale, and beside it what is added to round.
    let by = _mm_set1_epi32(scale.by | scale.round() << 16);
    let (down, up) = (
        _mm_cvtsi32_si128(scale.down as i32),
        _mm_cvtsi32_si128(scale.up as i32),
    );
    for eight in block.as_chunks_mut::<8>().0 {
        let v = load(eight);
        if _mm_testz_si128(v, v) != 0 {
            continue;
        }
        let scaled = |pairs| _mm_sll_epi32(_mm_sra_epi32(_mm_madd_epi16(pairs, by), down), up);
        let low = scaled(_mm_unpacklo_epi16(v, ones));
        let high = scaled(_mm_unpackhi_epi16(v, ones));
        store(_mm_packs_epi32(low, high), eight);
    }
}
