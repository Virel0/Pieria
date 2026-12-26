//! The deblocking filter on an edge's sixteen lines at once, with NEON, in bytes but for the
//! strong filter's sums: the arithmetic of `pieria-h264`'s own.

use std::arch::aarch64::{
    int8x16_t, uint8x16_t, uint16x8_t, vabdq_u8, vaddl_high_u8, vaddl_u8, vaddq_u8, vaddq_u16,
    vandq_u8, vbslq_u8, vcgezq_s8, vcltq_u8, vdupq_n_u8, veorq_u8, vget_low_u8, vhaddq_u8,
    vld1q_s8, vmaxq_u8, vmaxvq_u8, vminq_u8, vmovl_high_u8, vmovl_u8, vmvnq_u8, vqaddq_u8,
    vqsubq_u8, vreinterpretq_u8_s8, vrhaddq_u8, vrshrn_high_n_u16, vrshrn_n_u16, vshlq_n_u16,
    vshrq_n_u8, vst1q_u8, vsubq_u8, vzip1q_u8, vzip2q_u8,
};

use super::load_16;
use crate::deblock::Edge;

/// [`crate::simd::luma_down`] on aarch64.
#[inline(always)]
pub(in crate::simd) fn luma_down(lines: &mut [[u8; 16]; 8], e: &Edge) -> bool {
    neon!(luma_down_neon(lines, e))
}

/// [`crate::simd::luma_across`] on aarch64.
#[inline(always)]
pub(in crate::simd) fn luma_across(lines: &mut [[u8; 8]; 16], e: &Edge) -> bool {
    neon!(luma_across_neon(lines, e))
}

/// [`crate::simd::chroma_down`] on aarch64.
#[inline(always)]
pub(in crate::simd) fn chroma_down(lines: &mut [[u8; 16]; 4], e: &Edge) -> bool {
    neon!(chroma_down_neon(lines, e))
}

/// [`crate::simd::chroma_across`] on aarch64.
#[inline(always)]
pub(in crate::simd) fn chroma_across(lines: &mut [[u8; 4]; 16], e: &Edge) -> bool {
    neon!(chroma_across_neon(lines, e))
}

#[target_feature(enable = "neon")]
fn luma_down_neon(lines: &mut [[u8; 16]; 8], e: &Edge) -> bool {
    let Some(out) = luma(load(lines), e) else {
        return false;
    };
    store(lines, out);
    true
}

/// The lines in sixteen bytes two by two, turned into places across the edge and back.
#[target_feature(enable = "neon")]
fn luma_across_neon(lines: &mut [[u8; 8]; 16], e: &Edge) -> bool {
    let (rows, _) = lines.as_flattened_mut().as_chunks_mut::<16>();
    let Some(rows) = rows.first_chunk_mut::<8>() else {
        return false;
    };
    let Some(out) = luma(mixed(mixed(mixed(mixed(load(rows))))), e) else {
        return false;
    };
    store(rows, mixed(mixed(mixed(out))));
    true
}

#[target_feature(enable = "neon")]
fn chroma_down_neon(lines: &mut [[u8; 16]; 4], e: &Edge) -> bool {
    let Some(out) = chroma(load(lines), e) else {
        return false;
    };
    store(lines, out);
    true
}

/// As for luma, the lines four by four.
#[target_feature(enable = "neon")]
fn chroma_across_neon(lines: &mut [[u8; 4]; 16], e: &Edge) -> bool {
    let (rows, _) = lines.as_flattened_mut().as_chunks_mut::<16>();
    let Some(rows) = rows.first_chunk_mut::<4>() else {
        return false;
    };
    let Some(out) = chroma(mixed(mixed(mixed(mixed(load(rows))))), e) else {
        return false;
    };
    store(rows, mixed(mixed(out)));
    true
}

/// The bytes of the first half of the registers and of the second in turn. Among `2^n` bytes the
/// one at `i` goes to `i` with its `n` bits rotated up by one, so that as many times as a line's
/// number has bits put the lines' first bytes together, then their second ones and so on, and as
/// many as a place's number has put them back.
#[inline]
#[target_feature(enable = "neon")]
fn mixed<const N: usize>(v: [uint8x16_t; N]) -> [uint8x16_t; N] {
    let mut out = v;
    let (first, second) = v.split_at(N / 2);
    let pairs = first.iter().zip(second);
    for (out, (&a, &b)) in out.as_chunks_mut::<2>().0.iter_mut().zip(pairs) {
        *out = [vzip1q_u8(a, b), vzip2q_u8(a, b)];
    }
    out
}

#[inline]
#[target_feature(enable = "neon")]
fn load<const N: usize>(rows: &[[u8; 16]; N]) -> [uint8x16_t; N] {
    let mut out = [vdupq_n_u8(0); N];
    for (out, row) in out.iter_mut().zip(rows) {
        *out = load_16(row, 0);
    }
    out
}

#[inline]
#[target_feature(enable = "neon")]
fn store<const N: usize>(rows: &mut [[u8; 16]; N], v: [uint8x16_t; N]) {
    for (row, v) in rows.iter_mut().zip(v) {
        // SAFETY: the array holds the 16 bytes written.
        unsafe { vst1q_u8(row.as_mut_ptr(), v) };
    }
}

/// All ones in each lane where `|a − b| < t`.
#[inline]
#[target_feature(enable = "neon")]
fn closer(a: uint8x16_t, b: uint8x16_t, t: uint8x16_t) -> uint8x16_t {
    vcltq_u8(vabdq_u8(a, b), t)
}

/// Which lanes are filtered (8-468); `None` for none.
#[inline]
#[target_feature(enable = "neon")]
fn filtered([p1, p0, q0, q1]: [uint8x16_t; 4], e: &Edge, tc0: int8x16_t) -> Option<uint8x16_t> {
    let (alpha, beta) = (vdupq_n_u8(e.alpha), vdupq_n_u8(e.beta));
    let sides = vandq_u8(closer(p1, p0, beta), closer(q1, q0, beta));
    let on = vandq_u8(vandq_u8(closer(p0, q0, alpha), sides), vcgezq_s8(tc0));
    (vmaxvq_u8(on) != 0).then_some(on)
}

/// Each lane's tC0.
#[inline]
#[target_feature(enable = "neon")]
fn tc0(e: &Edge) -> int8x16_t {
    // SAFETY: the array holds the 16 bytes read.
    unsafe { vld1q_s8(e.tc0.as_ptr()) }
}

/// p0 and q0 below strength 4 (8-470 to 8-473, 8-477): moved towards each other by
/// `Δ = (4 (q0 − p0) + (p1 − q1) + 4) >> 3`, held to ±`tc`, which is 0 in lanes that stay.
///
/// With `~x` for `255 − x`: `(p1 − q1) >> 2` is `g − 64`, `g` being half of the rounded mean of p1
/// and `~q1`; and `q0 − p0` is `q0 + ~p0 − 255`, twice `h` and its low bit `l`. So Δ is `h + ((l +
/// g) >> 1) − 159`. How far it is above 0 and how far below are taken apart, by saturating bytes
/// and held to `tc`, which is far under where the sum saturates.
#[inline]
#[target_feature(enable = "neon")]
fn step([p1, p0, q0, q1]: [uint8x16_t; 4], tc: uint8x16_t) -> [uint8x16_t; 2] {
    let g = vshrq_n_u8::<1>(vrhaddq_u8(p1, vmvnq_u8(q1)));
    let not_p0 = vmvnq_u8(p0);
    let l = vandq_u8(veorq_u8(q0, not_p0), vdupq_n_u8(1));
    let h = vhaddq_u8(q0, not_p0);
    let m = vhaddq_u8(l, g);
    let middle = vdupq_n_u8(159);
    let up = vminq_u8(vqsubq_u8(vqaddq_u8(h, m), middle), tc);
    let down = vminq_u8(vqsubq_u8(vqsubq_u8(middle, h), m), tc);
    [
        vqsubq_u8(vqaddq_u8(p0, up), down),
        vqaddq_u8(vqsubq_u8(q0, up), down),
    ]
}

/// p1 or q1 below strength 4 (8-479, 8-480): the mean of p2 and `middle`, that of p0 and q0, held
/// to ±`t` from p1.
#[inline]
#[target_feature(enable = "neon")]
fn towards(p2: uint8x16_t, p1: uint8x16_t, middle: uint8x16_t, t: uint8x16_t) -> uint8x16_t {
    let least = vmaxq_u8(vhaddq_u8(p2, middle), vqsubq_u8(p1, t));
    vminq_u8(least, vqaddq_u8(p1, t))
}

/// A luma edge filtered: p3 to q3; `None` where nothing changes.
#[inline]
#[target_feature(enable = "neon")]
fn luma(v: [uint8x16_t; 8], e: &Edge) -> Option<[uint8x16_t; 8]> {
    let [p3, p2, p1, p0, q0, q1, q2, q3] = v;
    let tc0 = tc0(e);
    let on = filtered([p1, p0, q0, q1], e, tc0)?;
    let beta = vdupq_n_u8(e.beta);
    let ap = vandq_u8(closer(p2, p0, beta), on);
    let aq = vandq_u8(closer(q2, q0, beta), on);
    if !e.strong {
        // tC is tC0 and one for each of ap and aq (8-469), whose ones are −1.
        let tc0 = vreinterpretq_u8_s8(tc0);
        let tc = vandq_u8(vsubq_u8(vsubq_u8(tc0, ap), aq), on);
        let [n0, m0] = step([p1, p0, q0, q1], tc);
        let middle = vrhaddq_u8(p0, q0);
        let n1 = towards(p2, p1, middle, vandq_u8(tc0, ap));
        let m1 = towards(q2, q1, middle, vandq_u8(tc0, aq));
        return Some([p3, p2, n1, n0, m0, m1, q2, q3]);
    }
    let near = closer(p0, q0, vdupq_n_u8((e.alpha >> 2) + 2));
    let [n0, n1, n2] = strong([p3, p2, p1, p0, q0, q1], vandq_u8(ap, near));
    let [m0, m1, m2] = strong([q3, q2, q1, q0, p0, p1], vandq_u8(aq, near));
    let pick = |new, old| vbslq_u8(on, new, old);
    Some([
        p3,
        pick(n2, p2),
        pick(n1, p1),
        pick(n0, p0),
        pick(m0, q0),
        pick(m1, q1),
        pick(m2, q2),
        q3,
    ])
}

/// p0, p1 and p2 at strength 4 (8.7.2.4) where `far`, else p0 alone; q's with the places
/// changed over.
#[inline]
#[target_feature(enable = "neon")]
fn strong([p3, p2, p1, p0, q0, q1]: [uint8x16_t; 6], far: uint8x16_t) -> [uint8x16_t; 3] {
    let add = |[a, b]: [uint16x8_t; 2], [c, d]: [uint16x8_t; 2]| [vaddq_u16(a, c), vaddq_u16(b, d)];
    let sum = |a, b| {
        [
            vaddl_u8(vget_low_u8(a), vget_low_u8(b)),
            vaddl_high_u8(a, b),
        ]
    };
    let wide = |a| [vmovl_u8(vget_low_u8(a)), vmovl_high_u8(a)];
    let twice = |[a, b]: [uint16x8_t; 2]| [vshlq_n_u16::<1>(a), vshlq_n_u16::<1>(b)];
    let middle = add(sum(p1, p0), wide(q0));
    let all = add(middle, wide(p2));
    let [a, b] = add(sum(p2, q1), twice(middle));
    let s0 = vrshrn_high_n_u16::<3>(vrshrn_n_u16::<3>(a), b);
    let [a, b] = all;
    let s1 = vrshrn_high_n_u16::<2>(vrshrn_n_u16::<2>(a), b);
    let [a, b] = add(twice(sum(p3, p2)), all);
    let s2 = vrshrn_high_n_u16::<3>(vrshrn_n_u16::<3>(a), b);
    [
        vbslq_u8(far, s0, weak(p1, p0, q1)),
        vbslq_u8(far, s1, p1),
        vbslq_u8(far, s2, p2),
    ]
}

/// `(2 p1 + p0 + q1 + 2) >> 2`: the lost half of the first mean can't carry.
#[inline]
#[target_feature(enable = "neon")]
fn weak(p1: uint8x16_t, p0: uint8x16_t, q1: uint8x16_t) -> uint8x16_t {
    vrhaddq_u8(p1, vhaddq_u8(p0, q1))
}

/// A chroma edge filtered: p1 to q1; `None` where nothing changes.
#[inline]
#[target_feature(enable = "neon")]
fn chroma(v: [uint8x16_t; 4], e: &Edge) -> Option<[uint8x16_t; 4]> {
    let [p1, p0, q0, q1] = v;
    let tc0 = tc0(e);
    let on = filtered(v, e, tc0)?;
    if e.strong {
        let n0 = vbslq_u8(on, weak(p1, p0, q1), p0);
        let m0 = vbslq_u8(on, weak(q1, q0, p1), q0);
        return Some([p1, n0, m0, q1]);
    }
    let tc = vandq_u8(vaddq_u8(vreinterpretq_u8_s8(tc0), vdupq_n_u8(1)), on);
    let [n0, m0] = step(v, tc);
    Some([p1, n0, m0, q1])
}
