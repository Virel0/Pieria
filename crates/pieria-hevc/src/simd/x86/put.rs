//! Weighted predictions turned into samples with SSE4.1 ([`crate::simd`] says how it is exact): every line
//! in steps of eight, then of four and two, which make up any block's width.

use std::arch::x86_64::{
    __m128i, _mm_add_epi32, _mm_cvtsi32_si128, _mm_madd_epi16, _mm_max_epi16, _mm_min_epi16,
    _mm_packs_epi32, _mm_set1_epi16, _mm_set1_epi32, _mm_setzero_si128, _mm_sra_epi32,
    _mm_sub_epi16, _mm_unpackhi_epi16, _mm_unpacklo_epi16,
};

use super::{four, load, narrow, narrow_four, pair, unload};
use crate::inter::put::{Explicit, MIDDLE, Target};
use crate::plane::{Sample, lines_mut};

/// Four 16-bit numbers in the low half.
#[inline]
#[target_feature(enable = "sse4.1")]
fn load_four(v: &[i16; 4]) -> __m128i {
    four(&v.map(|v| v as u16))
}

/// [`crate::simd::put_weighted`] with SSE4.1: `p` weighted, or where `BOTH` is set `p` and `q`.
#[target_feature(enable = "sse4.1")]
pub(in crate::simd) fn put_weighted<S: Sample, const BOTH: bool>(
    to: Target<'_, S>,
    p: &[i16],
    q: &[i16],
    w: usize,
    bit_depth: u32,
    e: Explicit,
) {
    let [(w0, o0), (w1, o1)] = e.lists;
    let middle = i32::from(MIDDLE);
    // What each sum gets before it is shifted down, and each number after.
    let (weights, round, down, more) = if BOTH {
        let round = middle * (w0 + w1) + ((o0 + o1 + 1) << e.log2);
        ([w0, w1], round, e.log2 + 1, 0)
    } else {
        ([w0, 0], middle * w0 + (1 << (e.log2 - 1)), e.log2, o0)
    };
    let weights = pair(weights[0] as i16, weights[1] as i16);
    let (round, down) = (_mm_set1_epi32(round), _mm_cvtsi32_si128(down as i32));
    let (middle, more) = (_mm_set1_epi16(MIDDLE), _mm_set1_epi32(more));
    let (zero, most) = (_mm_setzero_si128(), _mm_set1_epi16((1 << bit_depth) - 1));
    let eight = |p: __m128i, q: __m128i| {
        let (p, q) = (_mm_sub_epi16(p, middle), _mm_sub_epi16(q, middle));
        let half = |beside: __m128i| {
            let sum = _mm_add_epi32(_mm_madd_epi16(beside, weights), round);
            _mm_add_epi32(_mm_sra_epi32(sum, down), more)
        };
        // Saturating to 16 bits changes nothing that the clip to a sample's range doesn't.
        let v = _mm_packs_epi32(
            half(_mm_unpacklo_epi16(p, q)),
            half(_mm_unpackhi_epi16(p, q)),
        );
        _mm_min_epi16(_mm_max_epi16(v, zero), most)
    };
    let from = p.chunks_exact(w).zip(q.chunks_exact(w));
    for (to, (p, q)) in lines_mut(to.data, to.at, to.stride, w).zip(from) {
        let (to8, to) = to.as_chunks_mut::<8>();
        let ((p8, p), (q8, q)) = (p.as_chunks::<8>(), q.as_chunks::<8>());
        for (to, (p, q)) in to8.iter_mut().zip(p8.iter().zip(q8)) {
            narrow(eight(load(p), load(q)), to);
        }
        let (to4, to) = to.as_chunks_mut::<4>();
        let ((p4, p), (q4, q)) = (p.as_chunks::<4>(), q.as_chunks::<4>());
        for (to, (p, q)) in to4.iter_mut().zip(p4.iter().zip(q4)) {
            narrow_four(eight(load_four(p), load_four(q)), to);
        }
        if let ([a, b], &[p0, p1], &[q0, q1]) = (to, p, q) {
            let v = eight(load_four(&[p0, p1, 0, 0]), load_four(&[q0, q1, 0, 0]));
            let [v0, v1, ..] = unload(v);
            (*a, *b) = (S::from_short(v0), S::from_short(v1));
        }
    }
}
