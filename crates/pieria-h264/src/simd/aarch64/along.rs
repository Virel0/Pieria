//! Horizontal edges filtered in place with NEON ([`crate::simd::luma_along`] and
//! [`crate::simd::chroma_along`]): the rows across the edge go from the window into registers,
//! are filtered, and the rows that changed are stored, with no array between. There is no
//! `unsafe` here but the call of the function compiled for NEON.

use std::arch::aarch64::{
    uint8x16_t, vcombine_u8, vcreate_u8, vgetq_lane_u64, vreinterpretq_u64_u8,
};

use super::deblock::{bytes, chroma_filter, luma_filter, reg};
use crate::simd::Edge;
use crate::simd::window::Window;

/// [`crate::simd::luma_along`] on aarch64.
#[inline(always)]
pub(in crate::simd) fn luma_along(w: &mut Window<'_, 16, 8>, e: &Edge) -> bool {
    // SAFETY: `luma_along_neon` needs NEON, which `has_neon` said the processor has before
    // the caller came here.
    unsafe { luma_along_neon(w, e) }
}

/// [`crate::simd::chroma_along`] on aarch64.
#[inline(always)]
pub(in crate::simd) fn chroma_along(
    cb: &mut Window<'_, 8, 4>,
    cr: &mut Window<'_, 8, 4>,
    e: &Edge,
) -> bool {
    // SAFETY: as for `luma_along`.
    unsafe { chroma_along_neon(cb, cr, e) }
}

/// [`crate::simd::luma_along`] with NEON. Only the strong filter changes p2 and q2.
#[inline]
#[target_feature(enable = "neon")]
fn luma_along_neon(w: &mut Window<'_, 16, 8>, e: &Edge) -> bool {
    let rows: [uint8x16_t; 8] = std::array::from_fn(|k| reg(&w.row(k)));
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

/// [`crate::simd::chroma_along`] with NEON: a row of Cb in a register's low half and the same
/// row of Cr in its high half.
#[inline]
#[target_feature(enable = "neon")]
fn chroma_along_neon(cb: &mut Window<'_, 8, 4>, cr: &mut Window<'_, 8, 4>, e: &Edge) -> bool {
    let half = |w: &Window<'_, 8, 4>, k| vcreate_u8(u64::from_le_bytes(w.row(k)));
    let rows: [uint8x16_t; 4] = std::array::from_fn(|k| vcombine_u8(half(cb, k), half(cr, k)));
    let Some(out) = chroma_filter(rows, e) else {
        return false;
    };
    for (k, new) in out.into_iter().enumerate() {
        let new = vreinterpretq_u64_u8(new);
        cb.put(k + 1, 0, vgetq_lane_u64::<0>(new).to_le_bytes());
        cr.put(k + 1, 0, vgetq_lane_u64::<1>(new).to_le_bytes());
    }
    true
}
