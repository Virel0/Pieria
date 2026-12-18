//! Vertical edges filtered in place with NEON ([`crate::simd::luma_across`] and
//! [`crate::simd::chroma_across`]): the edge's lines, rows of the plane, go from the window
//! into registers, are turned into lanes, filtered, turned back and stored, with no array
//! between. A row passes between the window and a register as an integer, so there is no
//! `unsafe` here but the call of the function compiled for NEON.

use std::arch::aarch64::{
    uint8x16_t, vcombine_u8, vcreate_u8, vgetq_lane_u64, vreinterpretq_u64_u8, vuzp1q_u8,
    vuzp2q_u8, vzip1q_u8, vzip2q_u8,
};

use super::deblock::{chroma_filter, luma_filter};
use super::transpose;
use crate::simd::Edge;
use crate::simd::window::Window;

/// [`crate::simd::luma_across`] on aarch64.
#[inline(always)]
pub(in crate::simd) fn luma_across(w: &mut Window<'_, 8, 16>, e: &Edge) -> bool {
    // SAFETY: `luma_across_neon` needs NEON, which `has_neon` said the processor has before
    // the caller came here.
    unsafe { luma_across_neon(w, e) }
}

/// [`crate::simd::chroma_across`] on aarch64.
#[inline(always)]
pub(in crate::simd) fn chroma_across(
    cb: &mut Window<'_, 4, 8>,
    cr: &mut Window<'_, 4, 8>,
    e: &Edge,
) -> bool {
    // SAFETY: as for `luma_across`.
    unsafe { chroma_across_neon(cb, cr, e) }
}

/// The halves of `v` as rows of 8 bytes.
#[inline]
#[target_feature(enable = "neon")]
fn halves(v: uint8x16_t) -> [[u8; 8]; 2] {
    let v = vreinterpretq_u64_u8(v);
    [
        vgetq_lane_u64::<0>(v).to_le_bytes(),
        vgetq_lane_u64::<1>(v).to_le_bytes(),
    ]
}

/// [`crate::simd::luma_across`] with NEON: rows `i` and `i + 8` share a register, so one 8x8
/// transpose of both halves gives each lane's 16 lines, and another the rows back.
#[inline]
#[target_feature(enable = "neon")]
fn luma_across_neon(w: &mut Window<'_, 8, 16>, e: &Edge) -> bool {
    let row = |i| vcreate_u8(u64::from_le_bytes(w.row(i)));
    let lanes = transpose(std::array::from_fn(|i| vcombine_u8(row(i), row(i + 8))));
    let Some([n2, n1, n0, m0, m1, m2]) = luma_filter(lanes, e) else {
        return false;
    };
    let [p3, .., q3] = lanes;
    for (i, pair) in transpose([p3, n2, n1, n0, m0, m1, m2, q3])
        .into_iter()
        .enumerate()
    {
        let [top, bottom] = halves(pair);
        w.put(i, 0, top);
        w.put(i + 8, 0, bottom);
    }
    true
}

/// Rows `from` to `from + 3` of `w`, one after another in a register.
#[inline]
#[target_feature(enable = "neon")]
fn four(w: &Window<'_, 4, 8>, from: usize) -> uint8x16_t {
    let two = |i: usize| {
        let ([a0, a1, a2, a3], [b0, b1, b2, b3]) = (w.row(i), w.row(i + 1));
        vcreate_u8(u64::from_le_bytes([a0, a1, a2, a3, b0, b1, b2, b3]))
    };
    vcombine_u8(two(from), two(from + 2))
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

/// [`crate::simd::chroma_across`] with NEON: Cb's 8 rows of p1 to q1 then Cr's, four rows a
/// register; taking every other byte twice sorts them into the four lanes.
#[inline]
#[target_feature(enable = "neon")]
fn chroma_across_neon(cb: &mut Window<'_, 4, 8>, cr: &mut Window<'_, 4, 8>, e: &Edge) -> bool {
    let (r0, r1, r2, r3) = (four(cb, 0), four(cb, 4), four(cr, 0), four(cr, 4));
    // Samples 0 and 2 of every row, and samples 1 and 3.
    let (even_cb, odd_cb) = (vuzp1q_u8(r0, r1), vuzp2q_u8(r0, r1));
    let (even_cr, odd_cr) = (vuzp1q_u8(r2, r3), vuzp2q_u8(r2, r3));
    let lanes = [
        vuzp1q_u8(even_cb, even_cr),
        vuzp1q_u8(odd_cb, odd_cr),
        vuzp2q_u8(even_cb, even_cr),
        vuzp2q_u8(odd_cb, odd_cr),
    ];
    let Some([n0, m0]) = chroma_filter(lanes, e) else {
        return false;
    };
    // Each line's p0 and q0 side by side: Cb's lines, then Cr's.
    let [cb_top, cb_bottom] = halves(vzip1q_u8(n0, m0));
    let [cr_top, cr_bottom] = halves(vzip2q_u8(n0, m0));
    put_pairs(cb, 0, cb_top);
    put_pairs(cb, 4, cb_bottom);
    put_pairs(cr, 0, cr_top);
    put_pairs(cr, 4, cr_bottom);
    true
}
