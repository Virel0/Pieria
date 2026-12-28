//! The interpolation filters' sums for samples of 8 bits with SSE4.1: sixteen places at
//! once, two taps at a time, the samples of both interleaved and multiplied by the pair of
//! taps (`inter/taps.rs` has the arithmetic and its twin, `inter/walk.rs` the way over a
//! block). The products of a pair fit 16 bits with their sign, which a test checks of
//! every filter; the sums of pairs wrap as the arithmetic wants.

use std::arch::x86_64::{
    __m128i, _mm_add_epi16, _mm_loadl_epi64, _mm_loadu_si128, _mm_maddubs_epi16, _mm_packus_epi16,
    _mm_set1_epi16, _mm_srli_epi16, _mm_storel_epi64, _mm_storeu_si128, _mm_subs_epu16,
    _mm_unpackhi_epi8, _mm_unpacklo_epi8,
};

use super::Sse41;
use crate::inter::taps::{Block, START, plain};
use crate::inter::walk::{Sums, walk};

/// The taps of a filter, two to each 16 bits, the first of them in the low byte. The last
/// field says the processor has SSE4.1, which every function here needs.
#[derive(Clone, Copy)]
struct Taps([__m128i; 4], Sse41);

/// The samples the sums stand for: `Round2`, less what the sums started above, held to a
/// byte. Two registers of eight sums give sixteen samples.
#[inline]
#[target_feature(enable = "sse4.1")]
fn finish(low: __m128i, high: __m128i) -> __m128i {
    let one = |sums| _mm_subs_epu16(_mm_srli_epi16::<7>(sums), _mm_set1_epi16(128));
    _mm_packus_epi16(one(low), one(high))
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn sixteen(Taps(taps, _): Taps, from: [&[u8; 16]; 8]) -> [u8; 16] {
    // SAFETY: each array holds the 16 bytes read, and the load needs no alignment.
    let [a, b, c, d, e, f, g, h] =
        from.map(|from| unsafe { _mm_loadu_si128(from.as_ptr().cast()) });
    let start = _mm_set1_epi16(START as i16);
    let (mut low, mut high) = (start, start);
    for ((a, b), taps) in [(a, b), (c, d), (e, f), (g, h)].into_iter().zip(taps) {
        low = _mm_add_epi16(low, _mm_maddubs_epi16(_mm_unpacklo_epi8(a, b), taps));
        high = _mm_add_epi16(high, _mm_maddubs_epi16(_mm_unpackhi_epi8(a, b), taps));
    }
    let mut made = [0; 16];
    // SAFETY: the array holds the 16 bytes written, and the store needs no alignment.
    unsafe { _mm_storeu_si128(made.as_mut_ptr().cast(), finish(low, high)) };
    made
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn eight(Taps(taps, _): Taps, from: [&[u8; 8]; 8]) -> [u8; 8] {
    // SAFETY: each array holds the 8 bytes read, and the load needs no alignment.
    let [a, b, c, d, e, f, g, h] =
        from.map(|from| unsafe { _mm_loadl_epi64(from.as_ptr().cast()) });
    let mut sums = _mm_set1_epi16(START as i16);
    for ((a, b), taps) in [(a, b), (c, d), (e, f), (g, h)].into_iter().zip(taps) {
        sums = _mm_add_epi16(sums, _mm_maddubs_epi16(_mm_unpacklo_epi8(a, b), taps));
    }
    let mut made = [0; 8];
    // SAFETY: the array holds the 8 bytes written, and the store needs no alignment.
    unsafe { _mm_storel_epi64(made.as_mut_ptr().cast(), finish(sums, sums)) };
    made
}

impl Sums for Taps {
    #[inline(always)]
    fn sixteen(self, from: [&[u8; 16]; 8]) -> [u8; 16] {
        // SAFETY: `self.1` says the processor has SSE4.1.
        unsafe { sixteen(self, from) }
    }

    #[inline(always)]
    fn eight(self, from: [&[u8; 8]; 8]) -> [u8; 8] {
        // SAFETY: `self.1` says the processor has SSE4.1.
        unsafe { eight(self, from) }
    }
}

/// A pair of taps in each 16 bits, the first in the low byte.
#[inline]
#[target_feature(enable = "sse4.1")]
fn pair(first: i16, second: i16) -> __m128i {
    _mm_set1_epi16(((second as u16) << 8 | (first as u16 & 0xFF)) as i16)
}

/// [`crate::simd::eight_tap`] with SSE4.1.
#[target_feature(enable = "sse4.1")]
pub(crate) fn run(block: Block<'_, u8>, has: Sse41) {
    let t = block.taps;
    // A whole sample's filter has a tap of 128, which is no byte with a sign.
    if t.iter().any(|tap| !(-128..128).contains(tap)) {
        return plain(block);
    }
    let pairs = [
        pair(t[0], t[1]),
        pair(t[2], t[3]),
        pair(t[4], t[5]),
        pair(t[6], t[7]),
    ];
    walk(Taps(pairs, has), block);
}
