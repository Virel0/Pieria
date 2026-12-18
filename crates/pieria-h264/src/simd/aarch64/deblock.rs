//! The deblocking filter's arithmetic with NEON ([`crate::simd::luma_edge`] and
//! [`crate::simd::chroma_edge`]): 16 lanes of bytes, sums in 16-bit halves.

use std::arch::aarch64::{
    int8x16_t, int16x8_t, uint8x16_t, vabdq_u8, vaddl_high_u8, vaddl_u8, vaddq_s16, vaddq_u8,
    vaddq_u16, vaddw_high_u8, vaddw_u8, vandq_u8, vbslq_u8, vcgezq_s8, vcltq_u8, vcombine_u8,
    vdup_n_u8, vdupq_n_s8, vdupq_n_u8, vget_high_s8, vget_low_s8, vget_low_u8, vld1q_s8, vld1q_u8,
    vmaxq_s16, vmaxvq_u8, vminq_s16, vmovl_high_u8, vmovl_s8, vmovl_u8, vnegq_s16,
    vqmovun_high_s16, vqmovun_s16, vreinterpretq_s8_u8, vreinterpretq_s16_u16, vrhaddq_u8,
    vrshrn_high_n_u16, vrshrn_n_u16, vrshrq_n_s16, vshlq_n_s16, vshlq_n_u16, vshrq_n_s16,
    vshrq_n_u8, vst1q_u8, vsubl_high_u8, vsubl_u8, vsubq_s8, vsubq_s16,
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

/// The rows of an edge as registers.
#[inline]
#[target_feature(enable = "neon")]
fn load<const K: usize>(rows: &[[u8; 16]; K]) -> [uint8x16_t; K] {
    let mut v = [vdupq_n_u8(0); K];
    for (reg, row) in v.iter_mut().zip(rows) {
        // SAFETY: the load reads the 16 bytes of an array of 16.
        *reg = unsafe { vld1q_u8(row.as_ptr()) };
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

/// The 16-bit halves of Δ (8-470 or 8-477), `((q0 - p0) * 4 + (p1 - q1) + 4) >> 3` clipped to
/// ±`tc`.
#[inline]
#[target_feature(enable = "neon")]
fn delta([p1, p0, q0, q1]: [uint8x16_t; 4], tc: int8x16_t) -> [int16x8_t; 2] {
    let s = vreinterpretq_s16_u16;
    let lo = vaddq_s16(
        vshlq_n_s16::<2>(s(vsubl_u8(vget_low_u8(q0), vget_low_u8(p0)))),
        s(vsubl_u8(vget_low_u8(p1), vget_low_u8(q1))),
    );
    let hi = vaddq_s16(
        vshlq_n_s16::<2>(s(vsubl_high_u8(q0, p0))),
        s(vsubl_high_u8(p1, q1)),
    );
    let clip = |x: int16x8_t, tc: int16x8_t| vminq_s16(vmaxq_s16(x, vnegq_s16(tc)), tc);
    [
        clip(vrshrq_n_s16::<3>(lo), vmovl_s8(vget_low_s8(tc))),
        clip(vrshrq_n_s16::<3>(hi), vmovl_s8(vget_high_s8(tc))),
    ]
}

/// `s + d` for each lane, clipped to 8 bits (`Clip1`), or `s - d` where `minus`.
#[inline]
#[target_feature(enable = "neon")]
fn add_clip(s: uint8x16_t, [lo, hi]: [int16x8_t; 2], minus: bool) -> uint8x16_t {
    let w = vreinterpretq_s16_u16;
    let (sl, sh) = (w(vmovl_u8(vget_low_u8(s))), w(vmovl_high_u8(s)));
    let (l, h) = if minus {
        (vsubq_s16(sl, lo), vsubq_s16(sh, hi))
    } else {
        (vaddq_s16(sl, lo), vaddq_s16(sh, hi))
    };
    vqmovun_high_s16(vqmovun_s16(l), h)
}

/// p1 (or q1) of the normal filter where `ap` (8-479): `p1 + Clip3(-tC0, tC0, (p2 + ((p0 + q0 +
/// 1) >> 1) - (p1 << 1)) >> 1)`, which stays within 0 to 255.
#[inline]
#[target_feature(enable = "neon")]
fn second(p2: uint8x16_t, p1: uint8x16_t, avg: uint8x16_t, tc0: int8x16_t) -> uint8x16_t {
    let s = vreinterpretq_s16_u16;
    let lo = vsubq_s16(
        s(vaddl_u8(vget_low_u8(p2), vget_low_u8(avg))),
        s(vshlq_n_u16::<1>(vmovl_u8(vget_low_u8(p1)))),
    );
    let hi = vsubq_s16(
        s(vaddl_high_u8(p2, avg)),
        s(vshlq_n_u16::<1>(vmovl_high_u8(p1))),
    );
    let clip = |x: int16x8_t, tc: int16x8_t| vminq_s16(vmaxq_s16(x, vnegq_s16(tc)), tc);
    let lo = clip(vshrq_n_s16::<1>(lo), vmovl_s8(vget_low_s8(tc0)));
    let hi = clip(vshrq_n_s16::<1>(hi), vmovl_s8(vget_high_s8(tc0)));
    add_clip(p1, [lo, hi], false)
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
/// chroma's p0 at bS 4 (8-488).
#[inline]
#[target_feature(enable = "neon")]
fn weak_side(p1: uint8x16_t, p0: uint8x16_t, q1: uint8x16_t) -> uint8x16_t {
    let lo = vaddw_u8(vaddl_u8(vget_low_u8(p1), vget_low_u8(q1)), vget_low_u8(p1));
    let hi = vaddw_high_u8(vaddl_high_u8(p1, q1), p1);
    vrshrn_high_n_u16::<2>(
        vrshrn_n_u16::<2>(vaddw_u8(lo, vget_low_u8(p0))),
        vaddw_high_u8(hi, p0),
    )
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
    let ap = vcltq_u8(vabdq_u8(p2, p0), beta);
    let aq = vcltq_u8(vabdq_u8(q2, q0), beta);
    let out = if e.strong {
        let near = vaddq_u8(vshrq_n_u8::<2>(alpha), vdupq_n_u8(2));
        let close = vcltq_u8(vabdq_u8(p0, q0), near);
        let [n0, n1, n2] = strong_side([p3, p2, p1, p0, q0, q1], vandq_u8(ap, close));
        let [m0, m1, m2] = strong_side([q3, q2, q1, q0, p0, p1], vandq_u8(aq, close));
        [n2, n1, n0, m0, m1, m2]
    } else {
        // tC = tC0 + ap + aq (8-469), the comparisons' all-ones being -1.
        let tc = vsubq_s8(
            vsubq_s8(tc0, vreinterpretq_s8_u8(ap)),
            vreinterpretq_s8_u8(aq),
        );
        let d = delta([p1, p0, q0, q1], tc);
        let avg = vrhaddq_u8(p0, q0);
        [
            p2,
            vbslq_u8(ap, second(p2, p1, avg, tc0), p1),
            add_clip(p0, d, false),
            add_clip(q0, d, true),
            vbslq_u8(aq, second(q2, q1, avg, tc0), q1),
            q2,
        ]
    };
    let [o0, o1, o2, o3, o4, o5] = out;
    Some([
        vbslq_u8(on, o0, p2),
        vbslq_u8(on, o1, p1),
        vbslq_u8(on, o2, p0),
        vbslq_u8(on, o3, q0),
        vbslq_u8(on, o4, q1),
        vbslq_u8(on, o5, q2),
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
    let (n0, m0) = if e.strong {
        (weak_side(p1, p0, q1), weak_side(q1, q0, p1))
    } else {
        // tC = tC0 + 1 (8-470).
        let d = delta([p1, p0, q0, q1], vsubq_s8(t.2, vdupq_n_s8(-1)));
        (add_clip(p0, d, false), add_clip(q0, d, true))
    };
    Some([vbslq_u8(on, n0, p0), vbslq_u8(on, m0, q0)])
}
