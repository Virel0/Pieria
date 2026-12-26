//! Predictions turned into samples, and residuals added to them, with SSE4.1 ([`crate::simd`] says
//! how it is exact): every line in steps of eight or sixteen, then of four and two, which make up
//! any block's width.

use std::arch::x86_64::{
    __m128i, _mm_add_epi32, _mm_adds_epi16, _mm_cvtsi32_si128, _mm_madd_epi16, _mm_max_epi16,
    _mm_min_epi16, _mm_packs_epi32, _mm_packus_epi16, _mm_set1_epi16, _mm_set1_epi32,
    _mm_setzero_si128, _mm_sra_epi16, _mm_sra_epi32, _mm_storeu_si128, _mm_sub_epi16,
    _mm_unpackhi_epi16, _mm_unpacklo_epi16,
};

use super::{four, load, narrow, narrow_four, pair, unload, wide};
use crate::inter::put::{Explicit, MIDDLE, Target};
use crate::plane::{PartMut, Sample, lines_mut};

/// Four 16-bit numbers in the low half.
#[inline]
#[target_feature(enable = "sse4.1")]
fn load_four(v: &[i16; 4]) -> __m128i {
    four(&v.map(|v| v as u16))
}

/// [`crate::simd::put_one`] with SSE4.1, or where `BOTH` is set [`crate::simd::put_mean`] of `p`
/// and `q`. The lines go sixteen samples at a time, then eight, four and two.
#[target_feature(enable = "sse4.1")]
pub(in crate::simd) fn put_plain<S: Sample, const BOTH: bool>(
    to: Target<'_, S>,
    [mut p, mut q]: [&[i16]; 2],
    w: usize,
    bit_depth: u32,
) {
    // What a sum gets before it is shifted down: MIDDLE for each prediction, and the rounding.
    let down = if BOTH { 15 } else { 14 } - bit_depth;
    let round = if BOTH { 2 * MIDDLE } else { MIDDLE } + (1 << (down - 1));
    let (round, down) = (_mm_set1_epi16(round), _mm_cvtsi32_si128(down as i32));
    let middle = _mm_set1_epi16(MIDDLE);
    let (zero, most) = (_mm_setzero_si128(), _mm_set1_epi16((1 << bit_depth) - 1));
    // The samples in 16-bit lanes; bytes are clipped as they are narrowed.
    let eight = |p: __m128i, q: __m128i| {
        let p = _mm_sub_epi16(p, middle);
        let sum = if BOTH {
            _mm_adds_epi16(p, _mm_sub_epi16(q, middle))
        } else {
            p
        };
        let v = _mm_sra_epi16(_mm_adds_epi16(sum, round), down);
        if size_of::<S>() == 1 {
            v
        } else {
            _mm_min_epi16(_mm_max_epi16(v, zero), most)
        }
    };
    let mut rows = to.data.get_mut(to.at..).unwrap_or_default();
    while let (Some((p0, p1)), Some((q0, q1))) = (p.split_at_checked(w), q.split_at_checked(w)) {
        let Some(line) = rows.get_mut(..w) else {
            return;
        };
        let (to16, line) = line.as_chunks_mut::<16>();
        let ((p16, p0), (q16, q0)) = (p0.as_chunks::<16>(), q0.as_chunks::<16>());
        for (to, (p, q)) in to16.iter_mut().zip(p16.iter().zip(q16)) {
            let ([pa, pb], [qa, qb]) = (halves(p), halves(q));
            narrow_both([eight(pa, qa), eight(pb, qb)], to);
        }
        let (to8, line) = line.as_chunks_mut::<8>();
        let ((p8, p0), (q8, q0)) = (p0.as_chunks::<8>(), q0.as_chunks::<8>());
        if let ([to], [p], [q]) = (to8, p8, q8) {
            narrow(eight(load(p), load(q)), to);
        }
        let (to4, line) = line.as_chunks_mut::<4>();
        let ((p4, p0), (q4, q0)) = (p0.as_chunks::<4>(), q0.as_chunks::<4>());
        if let ([to], [p], [q]) = (to4, p4, q4) {
            narrow_four(eight(load_four(p), load_four(q)), to);
        }
        if let ([a, b], &[pa, pb], &[qa, qb]) = (line, p0, q0) {
            let v = eight(load_four(&[pa, pb, 0, 0]), load_four(&[qa, qb, 0, 0]));
            let mut two = [S::default(); 4];
            narrow_four(v, &mut two);
            [*a, *b, ..] = two;
        }
        (p, q) = (p1, q1);
        if p.is_empty() {
            return;
        }
        rows = rows.get_mut(to.stride..).unwrap_or_default();
    }
}

/// [`crate::simd::add_block`] with SSE4.1, for a block of `N`.
#[target_feature(enable = "sse4.1")]
pub(in crate::simd) fn add_block<S: Sample, const N: usize>(
    to: Target<'_, S>,
    residual: &[i16],
    bit_depth: u32,
) {
    let (zero, most) = (_mm_setzero_si128(), _mm_set1_epi16((1 << bit_depth) - 1));
    // Bytes are clipped as they are narrowed.
    let sum = |s: __m128i, r: __m128i| {
        let v = _mm_adds_epi16(s, r);
        if size_of::<S>() == 1 {
            v
        } else {
            _mm_min_epi16(_mm_max_epi16(v, zero), most)
        }
    };
    let mut rows = to.data.get_mut(to.at..).unwrap_or_default();
    for r in residual.as_chunks::<N>().0.iter().take(N) {
        let Some(line) = rows.first_chunk_mut::<N>() else {
            return;
        };
        if let (Some(to), Some(r)) = (line.first_chunk_mut::<4>(), r.first_chunk())
            && N == 4
        {
            narrow_four(sum(four(to), load_four(r)), to);
        }
        if let (Some(to), Some(r)) = (line.first_chunk_mut::<8>(), r.first_chunk())
            && N == 8
        {
            narrow(sum(wide(to), load(r)), to);
        }
        for (to, r) in line.as_chunks_mut::<16>().0.iter_mut().zip(r.as_chunks().0) {
            let mut sums = halves(r);
            for (r, s) in sums.iter_mut().zip(to.as_chunks::<8>().0) {
                *r = sum(wide(s), *r);
            }
            narrow_both(sums, to);
        }
        rows = rows.get_mut(to.stride..).unwrap_or_default();
    }
}

/// The two registers of sixteen numbers.
#[inline]
#[target_feature(enable = "sse4.1")]
fn halves(v: &[i16; 16]) -> [__m128i; 2] {
    match v.as_chunks::<8>().0 {
        [a, b] => [load(a), load(b)],
        _ => [_mm_setzero_si128(); 2],
    }
}

/// Writes sixteen samples, bytes clipped to their range.
#[inline]
#[target_feature(enable = "sse4.1")]
fn narrow_both<S: Sample>([a, b]: [__m128i; 2], to: &mut [S; 16]) {
    if let PartMut::Bytes(to) = S::part_mut(to) {
        if let Some(to) = to.first_chunk_mut::<16>() {
            // SAFETY: the store writes the 16 bytes of an array of 16.
            unsafe {
                _mm_storeu_si128(to.as_mut_ptr().cast::<__m128i>(), _mm_packus_epi16(a, b));
            };
        }
        return;
    }
    if let [low, high] = to.as_chunks_mut::<8>().0 {
        narrow(a, low);
        narrow(b, high);
    }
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
