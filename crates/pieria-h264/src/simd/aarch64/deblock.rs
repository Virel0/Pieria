//! The deblocking filter's arithmetic with NEON ([`crate::simd::luma_edge`] and
//! [`crate::simd::chroma_edge`]): 16 lanes of bytes. The filter at bS below 4 stays in bytes
//! ([`step`], [`toward`]), as does [`weak_side`]; the strong filter's sums are worked in 16-bit
//! halves.

use std::arch::aarch64::{
    int8x16_t, uint8x16_t, vabdq_u8, vaddl_high_u8, vaddl_u8, vaddq_u8, vaddq_u16, vaddw_high_u8,
    vaddw_u8, vandq_u8, vbslq_u8, vcgezq_s8, vcltq_u8, vcombine_u8, vdup_n_u8, vdupq_n_u8,
    veorq_u8, vget_low_u8, vhaddq_u8, vld1q_s8, vld1q_u8, vmaxq_u8, vmaxvq_u8, vminq_u8, vmvnq_u8,
    vqaddq_u8, vqsubq_u8, vreinterpretq_u8_s8, vrhaddq_u8, vrshrn_high_n_u16, vrshrn_n_u16,
    vshlq_n_u16, vshrq_n_u8, vst1q_u8, vsubq_u8,
};

use crate::simd::Edge;

/// [`crate::simd::luma_edge`] on aarch64.
#[inline(always)]
pub(in crate::simd) fn luma_edge(rows: &mut [[u8; 16]; 8], e: &Edge) -> bool {
    // SAFETY: `luma_edge_neon` needs NEON, which `has_neon` said the processor has before the
    // caller came here.
    unsafe { luma_edge_neon(rows, e) }
}

/// [`crate::simd::chroma_edge`] on aarch64.
#[inline(always)]
pub(in crate::simd) fn chroma_edge(rows: &mut [[u8; 16]; 4], e: &Edge) -> bool {
    // SAFETY: as for `luma_edge`.
    unsafe { chroma_edge_neon(rows, e) }
}

/// A row of 16 samples as a register.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn reg(row: &[u8; 16]) -> uint8x16_t {
    // SAFETY: the load reads the 16 bytes of an array of 16.
    unsafe { vld1q_u8(row.as_ptr()) }
}

/// A register as a row of 16 samples.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn bytes(reg: uint8x16_t) -> [u8; 16] {
    let mut row = [0u8; 16];
    store(&mut row, reg);
    row
}

/// The rows of an edge as registers.
#[inline]
#[target_feature(enable = "neon")]
fn load<const K: usize>(rows: &[[u8; 16]; K]) -> [uint8x16_t; K] {
    let mut v = [vdupq_n_u8(0); K];
    for (r, row) in v.iter_mut().zip(rows) {
        *r = reg(row);
    }
    v
}

/// Stores `reg` into `row`.
#[inline]
#[target_feature(enable = "neon")]
fn store(row: &mut [u8; 16], reg: uint8x16_t) {
    // SAFETY: the store writes the 16 bytes of an array of 16.
    unsafe { vst1q_u8(row.as_mut_ptr(), reg) };
}

/// α and β of each half as vectors, and the lanes' tC0.
#[inline]
#[target_feature(enable = "neon")]
fn thresholds(e: &Edge) -> (uint8x16_t, uint8x16_t, int8x16_t) {
    let [a0, a1] = e.alpha;
    let [b0, b1] = e.beta;
    // SAFETY: the load reads the 16 bytes of an array of 16.
    let tc0 = unsafe { vld1q_s8(e.tc0.as_ptr()) };
    (
        vcombine_u8(vdup_n_u8(a0), vdup_n_u8(a1)),
        vcombine_u8(vdup_n_u8(b0), vdup_n_u8(b1)),
        tc0,
    )
}

/// `filterSamplesFlag` (8-468) of each lane: bS not 0 (every lane where `strong`), and the
/// three differences within α and β.
#[inline]
#[target_feature(enable = "neon")]
fn filtered(
    [p1, p0, q0, q1]: [uint8x16_t; 4],
    (alpha, beta, tc0): (uint8x16_t, uint8x16_t, int8x16_t),
    strong: bool,
) -> uint8x16_t {
    let near = vandq_u8(
        vcltq_u8(vabdq_u8(p0, q0), alpha),
        vandq_u8(
            vcltq_u8(vabdq_u8(p1, p0), beta),
            vcltq_u8(vabdq_u8(q1, q0), beta),
        ),
    );
    if strong {
        near
    } else {
        vandq_u8(near, vcgezq_s8(tc0))
    }
}

/// p0 and q0 of the filter at bS below 4 (8-470 to 8-473, 8-477): `Clip1(p0 + Δ)` and
/// `Clip1(q0 - Δ)` with Δ `((q0 - p0) * 4 + (p1 - q1) + 4) >> 3` clipped to ±`tc`, in bytes.
/// `tc` is at most 96, and 0 in a lane that isn't filtered, which keeps its samples.
///
/// With `~x` for `255 - x`: `(p1 - q1) >> 2` is `g - 64`, `g` being `(p1 + ~q1 + 1) >> 2`, a
/// rounded mean halved; and `q0 - p0` is `q0 + ~p0 - 255`, a sum of `2 h + l` with `l` its low
/// bit. Δ before clipping, `(q0 - p0 + 1 + ((p1 - q1) >> 2)) >> 1`, is then
/// `h + ((l + g) >> 1) - 159`, of which `h + m` is at most 319. It is taken in two parts, how far
/// it is above 0 and how far below, each by saturating bytes and cut at `tc`: where the sum
/// saturates at 255 the part above is 96 at least, so the cut gives `tc` all the same. Adding
/// one part and taking off the other, saturating, is `Clip1`.
#[inline]
#[target_feature(enable = "neon")]
fn step([p1, p0, q0, q1]: [uint8x16_t; 4], tc: uint8x16_t) -> [uint8x16_t; 2] {
    let g = vshrq_n_u8::<1>(vrhaddq_u8(p1, vmvnq_u8(q1)));
    let not_p0 = vmvnq_u8(p0);
    let l = vandq_u8(veorq_u8(q0, not_p0), vdupq_n_u8(1));
    let h = vhaddq_u8(q0, not_p0);
    let m = vhaddq_u8(l, g);
    let mid = vdupq_n_u8(159);
    let up = vminq_u8(vqsubq_u8(vqaddq_u8(h, m), mid), tc);
    let down = vminq_u8(vqsubq_u8(vqsubq_u8(mid, h), m), tc);
    [
        vqsubq_u8(vqaddq_u8(p0, up), down),
        vqaddq_u8(vqsubq_u8(q0, up), down),
    ]
}

/// p1 (or q1) of the filter at bS below 4 (8-479, 8-480): `p1 + Clip3(-t, t, (p2 + avg - (p1 <<
/// 1)) >> 1)`, `avg` being `(p0 + q0 + 1) >> 1`, in bytes: `(p2 + avg) >> 1` kept within `t` of
/// p1. `t` is tC0, or 0 in a lane that keeps its p1.
#[inline]
#[target_feature(enable = "neon")]
fn toward(p2: uint8x16_t, p1: uint8x16_t, avg: uint8x16_t, t: uint8x16_t) -> uint8x16_t {
    vminq_u8(
        vmaxq_u8(vhaddq_u8(p2, avg), vqsubq_u8(p1, t)),
        vqaddq_u8(p1, t),
    )
}

/// One side of the strong filter (8.7.2.4), p's as written (q's with the rows reversed): p0, p1
/// and p2 where `sp`, else p0 from p1, p0 and q1 and the rest kept.
#[inline]
#[target_feature(enable = "neon")]
fn strong_side([p3, p2, p1, p0, q0, q1]: [uint8x16_t; 6], sp: uint8x16_t) -> [uint8x16_t; 3] {
    // p1 + p0 + q0, each half.
    let sum_lo = vaddw_u8(vaddl_u8(vget_low_u8(p1), vget_low_u8(p0)), vget_low_u8(q0));
    let sum_hi = vaddw_high_u8(vaddl_high_u8(p1, p0), q0);
    // (p2 + 2 (p1 + p0 + q0) + q1 + 4) >> 3
    let a_lo = vaddq_u16(
        vaddl_u8(vget_low_u8(p2), vget_low_u8(q1)),
        vshlq_n_u16::<1>(sum_lo),
    );
    let a_hi = vaddq_u16(vaddl_high_u8(p2, q1), vshlq_n_u16::<1>(sum_hi));
    let s0 = vrshrn_high_n_u16::<3>(vrshrn_n_u16::<3>(a_lo), a_hi);
    // (p2 + p1 + p0 + q0 + 2) >> 2
    let s1 = vrshrn_high_n_u16::<2>(
        vrshrn_n_u16::<2>(vaddw_u8(sum_lo, vget_low_u8(p2))),
        vaddw_high_u8(sum_hi, p2),
    );
    // (2 p3 + 3 p2 + p1 + p0 + q0 + 4) >> 3
    let c_lo = vaddw_u8(
        vaddq_u16(
            vshlq_n_u16::<1>(vaddl_u8(vget_low_u8(p3), vget_low_u8(p2))),
            sum_lo,
        ),
        vget_low_u8(p2),
    );
    let c_hi = vaddw_high_u8(
        vaddq_u16(vshlq_n_u16::<1>(vaddl_high_u8(p3, p2)), sum_hi),
        p2,
    );
    let s2 = vrshrn_high_n_u16::<3>(vrshrn_n_u16::<3>(c_lo), c_hi);
    let weak = weak_side(p1, p0, q1);
    [
        vbslq_u8(sp, s0, weak),
        vbslq_u8(sp, s1, p1),
        vbslq_u8(sp, s2, p2),
    ]
}

/// `(2 p1 + p0 + q1 + 2) >> 2`: p0 of the strong filter where it doesn't reach p1 and p2, and
/// chroma's p0 at bS 4 (8-488). In bytes: the rounded mean of p1 with `(p0 + q1) >> 1`, whose
/// lost half can't carry.
#[inline]
#[target_feature(enable = "neon")]
fn weak_side(p1: uint8x16_t, p0: uint8x16_t, q1: uint8x16_t) -> uint8x16_t {
    vrhaddq_u8(p1, vhaddq_u8(p0, q1))
}

/// [`crate::simd::luma_edge`] with NEON.
#[inline]
#[target_feature(enable = "neon")]
fn luma_edge_neon(rows: &mut [[u8; 16]; 8], e: &Edge) -> bool {
    let Some(out) = luma_filter(load(rows), e) else {
        return false;
    };
    for (row, new) in rows.iter_mut().skip(1).zip(out) {
        store(row, new);
    }
    true
}

/// A luma edge's 16 lines filtered with `e`, from registers to registers: p3 to q3 in, p2 to
/// q2 out, or `None` where no line is filtered.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn luma_filter(
    [p3, p2, p1, p0, q0, q1, q2, q3]: [uint8x16_t; 8],
    e: &Edge,
) -> Option<[uint8x16_t; 6]> {
    let t = thresholds(e);
    let on = filtered([p1, p0, q0, q1], t, e.strong);
    if vmaxvq_u8(on) == 0 {
        return None;
    }
    let (alpha, beta, tc0) = t;
    let ap = vandq_u8(vcltq_u8(vabdq_u8(p2, p0), beta), on);
    let aq = vandq_u8(vcltq_u8(vabdq_u8(q2, q0), beta), on);
    if !e.strong {
        // tC = tC0 + ap + aq (8-469), the comparisons' all-ones being -1; 0 where the lane
        // isn't filtered, as is the tC0 its p1 or q1 moves by where ap or aq fails.
        let tc0 = vreinterpretq_u8_s8(tc0);
        let tc = vandq_u8(vsubq_u8(vsubq_u8(tc0, ap), aq), on);
        let [n0, m0] = step([p1, p0, q0, q1], tc);
        let avg = vrhaddq_u8(p0, q0);
        let n1 = toward(p2, p1, avg, vandq_u8(tc0, ap));
        let m1 = toward(q2, q1, avg, vandq_u8(tc0, aq));
        return Some([p2, n1, n0, m0, m1, q2]);
    }
    let near = vaddq_u8(vshrq_n_u8::<2>(alpha), vdupq_n_u8(2));
    let close = vcltq_u8(vabdq_u8(p0, q0), near);
    let [n0, n1, n2] = strong_side([p3, p2, p1, p0, q0, q1], vandq_u8(ap, close));
    let [m0, m1, m2] = strong_side([q3, q2, q1, q0, p0, p1], vandq_u8(aq, close));
    Some([
        vbslq_u8(on, n2, p2),
        vbslq_u8(on, n1, p1),
        vbslq_u8(on, n0, p0),
        vbslq_u8(on, m0, q0),
        vbslq_u8(on, m1, q1),
        vbslq_u8(on, m2, q2),
    ])
}

/// [`crate::simd::chroma_edge`] with NEON.
#[inline]
#[target_feature(enable = "neon")]
fn chroma_edge_neon(rows: &mut [[u8; 16]; 4], e: &Edge) -> bool {
    let Some([n0, m0]) = chroma_filter(load(rows), e) else {
        return false;
    };
    let [_, r0, r1, _] = rows;
    store(r0, n0);
    store(r1, m0);
    true
}

/// A chroma edge's 16 lines filtered with `e`, from registers to registers: p1 to q1 in, p0
/// and q0 out, or `None` where no line is filtered.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn chroma_filter(
    [p1, p0, q0, q1]: [uint8x16_t; 4],
    e: &Edge,
) -> Option<[uint8x16_t; 2]> {
    let t = thresholds(e);
    let on = filtered([p1, p0, q0, q1], t, e.strong);
    if vmaxvq_u8(on) == 0 {
        return None;
    }
    if e.strong {
        let (n0, m0) = (weak_side(p1, p0, q1), weak_side(q1, q0, p1));
        return Some([vbslq_u8(on, n0, p0), vbslq_u8(on, m0, q0)]);
    }
    // tC = tC0 + 1 (8-470), 0 where the lane isn't filtered.
    let tc = vandq_u8(vaddq_u8(vreinterpretq_u8_s8(t.2), vdupq_n_u8(1)), on);
    Some(step([p1, p0, q0, q1], tc))
}
