//! A sub-block's levels in the order they are coded in, with SSE4.1.

use std::arch::x86_64::{
    __m128i, _mm_cmpeq_epi8, _mm_loadl_epi64, _mm_loadu_si128, _mm_movemask_epi8, _mm_or_si128,
    _mm_packs_epi16, _mm_setzero_si128, _mm_shuffle_epi8, _mm_testz_si128, _mm_unpacklo_epi64,
};

use super::store;
use crate::simd::places;

/// For each scan, the shuffles that take the first eight levels and the last from the upper two
/// lines and the lower two. A byte that comes from the other two is zero.
static SHUFFLES: [[[[u8; 16]; 2]; 2]; 3] = [shuffles(0), shuffles(1), shuffles(2)];

#[allow(clippy::indexing_slicing, reason = "worked out at compile time")]
const fn shuffles(scan: usize) -> [[[u8; 16]; 2]; 2] {
    let places = places(scan);
    let mut out = [[[0x80; 16]; 2]; 2];
    let mut n = 0;
    while n < 32 {
        let place = places[n / 16][n % 16];
        out[n / 16][(place / 16) as usize][n % 16] = place % 16;
        n += 1;
    }
    out
}

/// [`crate::scan::gathered_twin`].
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn gathered(lines: [&[i16; 4]; 4], scan: usize) -> ([i16; 16], u32) {
    // SAFETY: each array holds the 8 bytes read.
    let [a, b, c, d] = lines.map(|line| unsafe { _mm_loadl_epi64(line.as_ptr().cast()) });
    let (upper, lower) = (_mm_unpacklo_epi64(a, b), _mm_unpacklo_epi64(c, d));
    let mut out = [0; 16];
    let any = _mm_or_si128(upper, lower);
    if _mm_testz_si128(any, any) != 0 {
        return (out, 0);
    }
    let [first, last] = SHUFFLES.get(scan).unwrap_or(&SHUFFLES[0]);
    let taken = |[from_upper, from_lower]: &[[u8; 16]; 2]| -> __m128i {
        // SAFETY: the arrays hold the 16 bytes read.
        let load = |places: &[u8; 16]| unsafe { _mm_loadu_si128(places.as_ptr().cast()) };
        _mm_or_si128(
            _mm_shuffle_epi8(upper, load(from_upper)),
            _mm_shuffle_epi8(lower, load(from_lower)),
        )
    };
    let (first, last) = (taken(first), taken(last));
    if let ([one, two], []) = out.as_chunks_mut::<8>() {
        store(first, one);
        store(last, two);
    }
    // Packed to bytes, a number that isn't zero stays so.
    let zeros = _mm_cmpeq_epi8(_mm_packs_epi16(first, last), _mm_setzero_si128());
    (out, _mm_movemask_epi8(zeros) as u32 ^ 0xFFFF)
}
