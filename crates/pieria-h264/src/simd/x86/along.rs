//! Horizontal edges filtered in place with SSE2 ([`crate::simd::luma_along`] and
//! [`crate::simd::chroma_along`]): the rows across the edge go from the window into registers,
//! are filtered, and the rows that changed are stored, with no array between. There is no
//! `unsafe` here but the call of the function compiled for SSE2.

use std::arch::x86_64::{
    __m128i, _mm_cvtsi64_si128, _mm_cvtsi128_si64, _mm_unpackhi_epi64, _mm_unpacklo_epi64,
};

use super::deblock::{bytes, chroma_filter, luma_filter, reg};
use crate::simd::Edge;
use crate::simd::window::Window;

/// [`crate::simd::luma_along`] on x86-64.
#[inline(always)]
pub(in crate::simd) fn luma_along(w: &mut Window<'_, 16, 8>, e: &Edge) -> bool {
    // SAFETY: `luma_along_sse2` needs SSE2, which `has_sse2` said the processor has before
    // the caller came here.
    unsafe { luma_along_sse2(w, e) }
}

/// [`crate::simd::chroma_along`] on x86-64.
#[inline(always)]
pub(in crate::simd) fn chroma_along(
    cb: &mut Window<'_, 8, 4>,
    cr: &mut Window<'_, 8, 4>,
    e: &Edge,
) -> bool {
    // SAFETY: as for `luma_along`.
    unsafe { chroma_along_sse2(cb, cr, e) }
}

/// [`crate::simd::luma_along`] with SSE2. Only the strong filter changes p2 and q2.
#[inline]
#[target_feature(enable = "sse2")]
fn luma_along_sse2(w: &mut Window<'_, 16, 8>, e: &Edge) -> bool {
    let rows: [__m128i; 8] = std::array::from_fn(|k| reg(&w.row(k)));
    let Some([n2, n1, n0, m0, m1, m2]) = luma_filter(rows, e) else {
        return false;
    };
    if e.strong {
        w.put(1, 0, bytes(n2));
        w.put(6, 0, bytes(m2));
    }
    w.put(2, 0, bytes(n1));
    w.put(3, 0, bytes(n0));
    w.put(4, 0, bytes(m0));
    w.put(5, 0, bytes(m1));
    true
}

/// [`crate::simd::chroma_along`] with SSE2: a row of Cb in a register's low half and the same
/// row of Cr in its high half.
#[inline]
#[target_feature(enable = "sse2")]
fn chroma_along_sse2(cb: &mut Window<'_, 8, 4>, cr: &mut Window<'_, 8, 4>, e: &Edge) -> bool {
    let half = |w: &Window<'_, 8, 4>, k| _mm_cvtsi64_si128(i64::from_le_bytes(w.row(k)));
    let rows: [__m128i; 4] = std::array::from_fn(|k| _mm_unpacklo_epi64(half(cb, k), half(cr, k)));
    let Some(out) = chroma_filter(rows, e) else {
        return false;
    };
    for (k, new) in out.into_iter().enumerate() {
        cb.put(k + 1, 0, _mm_cvtsi128_si64(new).to_le_bytes());
        cr.put(
            k + 1,
            0,
            _mm_cvtsi128_si64(_mm_unpackhi_epi64(new, new)).to_le_bytes(),
        );
    }
    true
}
