//! Sixteen lanes of a byte each with SSE4.1 ([`Bytes`]).

use std::arch::x86_64::{
    __m128i, _mm_add_epi8, _mm_adds_epi8, _mm_adds_epu8, _mm_and_si128, _mm_andnot_si128,
    _mm_cmpeq_epi8, _mm_cvtsi128_si32, _mm_cvtsi128_si64, _mm_extract_epi32, _mm_extract_epi64,
    _mm_loadu_si128, _mm_max_epu8, _mm_or_si128, _mm_packus_epi16, _mm_set_epi64x, _mm_set1_epi8,
    _mm_setzero_si128, _mm_srli_epi16, _mm_storeu_si128, _mm_sub_epi8, _mm_subs_epi8,
    _mm_subs_epu8, _mm_testz_si128, _mm_unpackhi_epi8, _mm_unpacklo_epi8, _mm_xor_si128,
};

use super::{Sse41, Words};
use crate::simd::bytes::Bytes;

/// Sixteen lanes of a byte.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Sixteen(__m128i, Sse41);

impl Sixteen {
    /// Each lane, a number with a sign, shifted right by `N`: there is no such instruction
    /// for bytes, so the number goes up by 128, is shifted in 16 bits with the bits of the
    /// byte above masked off, and comes down by 128 shifted as much.
    #[inline(always)]
    fn signed_shr<const N: i32>(self) -> Self {
        let top = 0x80u8 as i8;
        // SAFETY: `self.1` says the processor has SSE4.1.
        let up = unsafe { _mm_xor_si128(self.0, _mm_set1_epi8(top)) };
        // SAFETY: as above.
        let kept = unsafe { _mm_set1_epi8((0xFFu8 >> N) as i8) };
        // SAFETY: as above.
        let shifted = unsafe { _mm_and_si128(_mm_srli_epi16::<N>(up), kept) };
        // SAFETY: as above.
        Self(
            unsafe { _mm_sub_epi8(shifted, _mm_set1_epi8((0x80u8 >> N) as i8)) },
            self.1,
        )
    }
}

impl Bytes for Sixteen {
    type Has = Sse41;
    type Half = Words;

    #[inline(always)]
    fn splat(has: Sse41, v: u8) -> Self {
        // SAFETY: `has` says the processor has SSE4.1.
        Self(unsafe { _mm_set1_epi8(v as i8) }, has)
    }

    #[inline(always)]
    fn load(has: Sse41, from: &[u8; 16]) -> Self {
        // SAFETY: `has` says the processor has SSE4.1; the array holds the 16 bytes read,
        // and the load needs no alignment.
        Self(unsafe { _mm_loadu_si128(from.as_ptr().cast()) }, has)
    }

    #[inline(always)]
    fn store(self, to: &mut [u8; 16]) {
        // SAFETY: as in `splat`; the array holds the 16 bytes written, and the store needs
        // no alignment.
        unsafe { _mm_storeu_si128(to.as_mut_ptr().cast(), self.0) }
    }

    #[inline(always)]
    fn two(has: Sse41, low: &[u8; 8], high: &[u8; 8]) -> Self {
        let [low, high] = [low, high].map(|half| i64::from_ne_bytes(*half));
        // SAFETY: as in `splat`.
        Self(unsafe { _mm_set_epi64x(high, low) }, has)
    }

    #[inline(always)]
    fn store_two(self, low: &mut [u8; 8], high: &mut [u8; 8]) {
        // SAFETY: as in `splat`.
        *low = unsafe { _mm_cvtsi128_si64(self.0) }.to_ne_bytes();
        // SAFETY: as in `splat`.
        *high = unsafe { _mm_extract_epi64::<1>(self.0) }.to_ne_bytes();
    }

    #[inline(always)]
    fn fours(self) -> [[u8; 4]; 4] {
        // SAFETY: as in `splat`.
        let fours = unsafe {
            [
                _mm_cvtsi128_si32(self.0),
                _mm_extract_epi32::<1>(self.0),
                _mm_extract_epi32::<2>(self.0),
                _mm_extract_epi32::<3>(self.0),
            ]
        };
        fours.map(i32::to_ne_bytes)
    }

    #[inline(always)]
    fn mixed(self, other: Self) -> [Self; 2] {
        // SAFETY: as in `splat`.
        let first = unsafe { _mm_unpacklo_epi8(self.0, other.0) };
        // SAFETY: as in `splat`.
        let second = unsafe { _mm_unpackhi_epi8(self.0, other.0) };
        [Self(first, self.1), Self(second, self.1)]
    }

    #[inline(always)]
    fn apart(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        let (a, b) = unsafe {
            (
                _mm_subs_epu8(self.0, other.0),
                _mm_subs_epu8(other.0, self.0),
            )
        };
        // SAFETY: as in `splat`.
        Self(unsafe { _mm_or_si128(a, b) }, self.1)
    }

    #[inline(always)]
    fn most(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { _mm_max_epu8(self.0, other.0) }, self.1)
    }

    #[inline(always)]
    fn over(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { _mm_subs_epu8(self.0, other.0) }, self.1)
    }

    #[inline(always)]
    fn none(self) -> Self {
        // SAFETY: as in `splat`.
        Self(
            unsafe { _mm_cmpeq_epi8(self.0, _mm_setzero_si128()) },
            self.1,
        )
    }

    #[inline(always)]
    fn plus_capped(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { _mm_adds_epu8(self.0, other.0) }, self.1)
    }

    #[inline(always)]
    fn halved(self) -> Self {
        // SAFETY: as in `splat`.
        let shifted = unsafe { _mm_srli_epi16::<1>(self.0) };
        // SAFETY: as in `splat`.
        Self(
            unsafe { _mm_and_si128(shifted, _mm_set1_epi8(0x7F)) },
            self.1,
        )
    }

    #[inline(always)]
    fn and(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { _mm_and_si128(self.0, other.0) }, self.1)
    }

    #[inline(always)]
    fn without(self, mask: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { _mm_andnot_si128(mask.0, self.0) }, self.1)
    }

    #[inline(always)]
    fn or(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { _mm_or_si128(self.0, other.0) }, self.1)
    }

    #[inline(always)]
    fn differing(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { _mm_xor_si128(self.0, other.0) }, self.1)
    }

    #[inline(always)]
    fn pick(self, mask: Self, other: Self) -> Self {
        // The instruction that picks bytes takes a small processor several times as long as
        // these three.
        self.and(mask).or(other.without(mask))
    }

    #[inline(always)]
    fn any(self) -> bool {
        // SAFETY: as in `splat`.
        unsafe { _mm_testz_si128(self.0, self.0) == 0 }
    }

    #[inline(always)]
    fn signed_plus(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { _mm_adds_epi8(self.0, other.0) }, self.1)
    }

    #[inline(always)]
    fn signed_minus(self, other: Self) -> Self {
        // SAFETY: as in `splat`.
        Self(unsafe { _mm_subs_epi8(self.0, other.0) }, self.1)
    }

    #[inline(always)]
    fn signed_eighth(self) -> Self {
        self.signed_shr::<3>()
    }

    #[inline(always)]
    fn signed_half_up(self) -> Self {
        // SAFETY: as in `splat`.
        let up = unsafe { _mm_add_epi8(self.0, _mm_set1_epi8(1)) };
        Self(up, self.1).signed_shr::<1>()
    }

    #[inline(always)]
    fn halves(self) -> [Words; 2] {
        // SAFETY: as in `splat`.
        let low = unsafe { _mm_unpacklo_epi8(self.0, _mm_setzero_si128()) };
        // SAFETY: as in `splat`.
        let high = unsafe { _mm_unpackhi_epi8(self.0, _mm_setzero_si128()) };
        [Words(low, self.1), Words(high, self.1)]
    }

    #[inline(always)]
    fn joined([low, high]: [Words; 2]) -> Self {
        // SAFETY: `low.1` says the processor has SSE4.1.
        Self(unsafe { _mm_packus_epi16(low.0, high.0) }, low.1)
    }
}
