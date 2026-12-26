//! Vertical edges filtered in place with SSE2 ([`crate::simd::luma_across`] and
//! [`crate::simd::chroma_across`]): the edge's lines, rows of the plane, go from the window
//! into registers, are turned into lanes, filtered, turned back and stored, with no array
//! between. A row passes between the window and a register as an integer, so there is no
//! `unsafe` here but the call of the function compiled for SSE2.

use std::arch::x86_64::{
    __m128i, _mm_cvtsi32_si128, _mm_cvtsi64_si128, _mm_cvtsi128_si64, _mm_unpackhi_epi8,
    _mm_unpackhi_epi16, _mm_unpackhi_epi32, _mm_unpackhi_epi64, _mm_unpacklo_epi8,
    _mm_unpacklo_epi16, _mm_unpacklo_epi32, _mm_unpacklo_epi64,
};

use super::deblock::{chroma_filter, luma_filter};
use super::{lanes_of, rows_of};
use crate::simd::Edge;
use crate::simd::window::Window;

/// [`crate::simd::luma_across`] on x86-64.
#[inline(always)]
pub(in crate::simd) fn luma_across(w: &mut Window<'_, 8, 16>, e: &Edge) -> bool {
    // SAFETY: `luma_across_sse2` needs SSE2, which `has_sse2` said the processor has before
    // the caller came here.
    unsafe { luma_across_sse2(w, e) }
}

/// [`crate::simd::chroma_across`] on x86-64.
#[inline(always)]
pub(in crate::simd) fn chroma_across(
    cb: &mut Window<'_, 4, 8>,
    cr: &mut Window<'_, 4, 8>,
    e: &Edge,
) -> bool {
    // SAFETY: as for `luma_across`.
    unsafe { chroma_across_sse2(cb, cr, e) }
}

/// The halves of `v` as rows of 8 bytes.
#[inline]
#[target_feature(enable = "sse2")]
fn halves(v: __m128i) -> [[u8; 8]; 2] {
    [
        _mm_cvtsi128_si64(v).to_le_bytes(),
        _mm_cvtsi128_si64(_mm_unpackhi_epi64(v, v)).to_le_bytes(),
    ]
}

/// [`crate::simd::luma_across`] with SSE2.
#[inline]
#[target_feature(enable = "sse2")]
fn luma_across_sse2(w: &mut Window<'_, 8, 16>, e: &Edge) -> bool {
    let rows: [__m128i; 16] =
        std::array::from_fn(|i| _mm_cvtsi64_si128(i64::from_le_bytes(w.row(i))));
    let lanes = lanes_of(rows);
    let Some([n2, n1, n0, m0, m1, m2]) = luma_filter(lanes, e) else {
        return false;
    };
    if !e.strong {
        // bS below 4 leaves p3, p2, q2 and q3 as they are: each line's p1 to q1 side by side.
        let (pl, ph) = (_mm_unpacklo_epi8(n1, n0), _mm_unpackhi_epi8(n1, n0));
        let (ql, qh) = (_mm_unpacklo_epi8(m0, m1), _mm_unpackhi_epi8(m0, m1));
        let fours = [
            _mm_unpacklo_epi16(pl, ql),
            _mm_unpackhi_epi16(pl, ql),
            _mm_unpacklo_epi16(ph, qh),
            _mm_unpackhi_epi16(ph, qh),
        ];
        for (j, four) in fours.into_iter().enumerate() {
            let [
                [a0, a1, a2, a3, b0, b1, b2, b3],
                [c0, c1, c2, c3, d0, d1, d2, d3],
            ] = halves(four);
            w.put(4 * j, 2, [a0, a1, a2, a3]);
            w.put(4 * j + 1, 2, [b0, b1, b2, b3]);
            w.put(4 * j + 2, 2, [c0, c1, c2, c3]);
            w.put(4 * j + 3, 2, [d0, d1, d2, d3]);
        }
        return true;
    }
    let [p3, .., q3] = lanes;
    for (j, pair) in rows_of([p3, n2, n1, n0, m0, m1, m2, q3])
        .into_iter()
        .enumerate()
    {
        let [first, second] = halves(pair);
        w.put(2 * j, 0, first);
        w.put(2 * j + 1, 0, second);
    }
    true
}

/// Stores p0 and q0 of four lines, a pair of bytes a line in `pairs`, over bytes 1 and 2 of
/// rows `from..from + 4` of `w`.
#[inline(always)]
fn put_pairs(w: &mut Window<'_, 4, 8>, from: usize, pairs: [u8; 8]) {
    let [a0, a1, b0, b1, c0, c1, d0, d1] = pairs;
    w.put(from, 1, [a0, a1]);
    w.put(from + 1, 1, [b0, b1]);
    w.put(from + 2, 1, [c0, c1]);
    w.put(from + 3, 1, [d0, d1]);
}

/// [`crate::simd::chroma_across`] with SSE2: Cb's 8 rows of p1 to q1 then Cr's, interleaved by
/// bytes, by pairs, by fours and by eights into the four lanes.
#[inline]
#[target_feature(enable = "sse2")]
fn chroma_across_sse2(cb: &mut Window<'_, 4, 8>, cr: &mut Window<'_, 4, 8>, e: &Edge) -> bool {
    let row = |w: &Window<'_, 4, 8>, i| _mm_cvtsi32_si128(i32::from_le_bytes(w.row(i)));
    // a: two rows, byte by byte; b: four rows, sample by sample.
    let four = |w: &Window<'_, 4, 8>, i| {
        _mm_unpacklo_epi16(
            _mm_unpacklo_epi8(row(w, i), row(w, i + 1)),
            _mm_unpacklo_epi8(row(w, i + 2), row(w, i + 3)),
        )
    };
    let (b0, b1, b2, b3) = (four(cb, 0), four(cb, 4), four(cr, 0), four(cr, 4));
    // c: a component's eight rows, p1 and p0 (lo) and q0 and q1 (hi).
    let (c0l, c0h) = (_mm_unpacklo_epi32(b0, b1), _mm_unpackhi_epi32(b0, b1));
    let (c1l, c1h) = (_mm_unpacklo_epi32(b2, b3), _mm_unpackhi_epi32(b2, b3));
    let lanes = [
        _mm_unpacklo_epi64(c0l, c1l),
        _mm_unpackhi_epi64(c0l, c1l),
        _mm_unpacklo_epi64(c0h, c1h),
        _mm_unpackhi_epi64(c0h, c1h),
    ];
    let Some([n0, m0]) = chroma_filter(lanes, e) else {
        return false;
    };
    // Each line's p0 and q0 side by side: Cb's lines, then Cr's.
    let [cb_top, cb_bottom] = halves(_mm_unpacklo_epi8(n0, m0));
    let [cr_top, cr_bottom] = halves(_mm_unpackhi_epi8(n0, m0));
    put_pairs(cb, 0, cb_top);
    put_pairs(cb, 4, cb_bottom);
    put_pairs(cr, 0, cr_top);
    put_pairs(cr, 4, cr_bottom);
    true
}
