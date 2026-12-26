//! The transforms and quantisation, with NEON.

use std::arch::aarch64::{
    int16x4_t, int16x8_t, uint16x4_t, vabsq_s16, vadd_s16, vaddq_s16, vaddq_u32, vbslq_s16,
    vcltzq_s16, vcombine_s16, vcombine_u16, vcreate_u8, vdupq_n_s16, vdupq_n_s32, vdupq_n_u32,
    vget_high_s16, vget_high_u16, vget_lane_u64, vget_low_s16, vget_low_u16, vld1q_s16, vmovl_u8,
    vmovn_u32, vmull_u16, vnegq_s16, vqmovun_s16, vreinterpret_s16_s32, vreinterpret_s32_s16,
    vreinterpret_u64_u8, vreinterpretq_s16_u16, vreinterpretq_u16_s16, vrshrq_n_s16, vshl_n_s16,
    vshlq_u32, vshrq_n_s16, vst1q_s16, vsub_s16, vsubq_s16, vtrn1_s16, vtrn2_s16, vzip1_s32,
    vzip2_s32,
};

use super::measures::{trade_1, trade_2, trade_4};

/// [`crate::transform::forward_4x4`] on aarch64.
#[inline(always)]
pub(in crate::simd) fn forward_4x4(r: &[[i16; 4]; 4]) -> [i16; 16] {
    neon!(forward_4x4_neon(r))
}

/// [`crate::transform::forward_8x8`] on aarch64.
#[inline(always)]
pub(in crate::simd) fn forward_8x8(r: &[[i16; 8]; 8]) -> [i16; 64] {
    neon!(forward_8x8_neon(r))
}

/// [`crate::transform::add_8x8`] on aarch64.
#[inline(always)]
pub(in crate::simd) fn add_8x8(d: &[i32; 64], prediction: &[[u8; 8]; 8]) -> [[u8; 8]; 8] {
    neon!(add_8x8_neon(d, prediction))
}

/// [`crate::quant::levels_twin`] on aarch64.
#[inline(always)]
pub(in crate::simd) fn levels<const N: usize>(
    w: &[i16; N],
    by: &[i16; N],
    rounding: (i32, u32),
) -> [i16; N] {
    neon!(levels_neon(w, by, rounding))
}

/// Eight values as a register.
#[inline]
#[target_feature(enable = "neon")]
fn load(v: &[i16; 8]) -> int16x8_t {
    // SAFETY: the array holds the 8 values read.
    unsafe { vld1q_s16(v.as_ptr()) }
}

/// A register as eight values.
#[inline]
#[target_feature(enable = "neon")]
fn store(into: &mut [i16; 8], v: int16x8_t) {
    // SAFETY: the array holds the 8 values written.
    unsafe { vst1q_s16(into.as_mut_ptr(), v) };
}

/// One pass of the 4x4 forward transform, four columns at once.
#[inline]
#[target_feature(enable = "neon")]
fn forward_4([a, b, c, d]: [int16x4_t; 4]) -> [int16x4_t; 4] {
    let (s0, s1) = (vadd_s16(a, d), vadd_s16(b, c));
    let (d0, d1) = (vsub_s16(a, d), vsub_s16(b, c));
    [
        vadd_s16(s0, s1),
        vadd_s16(vshl_n_s16::<1>(d0), d1),
        vsub_s16(s0, s1),
        vsub_s16(d0, vshl_n_s16::<1>(d1)),
    ]
}

/// Four lines of four with lines and columns changed over.
#[inline]
#[target_feature(enable = "neon")]
fn turned_4([a, b, c, d]: [int16x4_t; 4]) -> [int16x4_t; 4] {
    let wide = |v| vreinterpret_s32_s16(v);
    let (ab, ab2) = (wide(vtrn1_s16(a, b)), wide(vtrn2_s16(a, b)));
    let (cd, cd2) = (wide(vtrn1_s16(c, d)), wide(vtrn2_s16(c, d)));
    [
        vreinterpret_s16_s32(vzip1_s32(ab, cd)),
        vreinterpret_s16_s32(vzip1_s32(ab2, cd2)),
        vreinterpret_s16_s32(vzip2_s32(ab, cd)),
        vreinterpret_s16_s32(vzip2_s32(ab2, cd2)),
    ]
}

#[inline]
#[target_feature(enable = "neon")]
fn forward_4x4_neon(r: &[[i16; 4]; 4]) -> [i16; 16] {
    let mut out = [0; 16];
    let [top, bottom] = r.as_flattened().as_chunks().0 else {
        return out;
    };
    let (top, bottom) = (load(top), load(bottom));
    let rows = [
        vget_low_s16(top),
        vget_high_s16(top),
        vget_low_s16(bottom),
        vget_high_s16(bottom),
    ];
    let [a, b, c, d] = forward_4(turned_4(forward_4(turned_4(rows))));
    if let [first, second] = out.as_chunks_mut::<8>().0 {
        store(first, vcombine_s16(a, b));
        store(second, vcombine_s16(c, d));
    }
    out
}

/// One pass of the 8x8 forward transform, eight columns at once, as the twin's `forward_8`.
#[inline]
#[target_feature(enable = "neon")]
fn forward_8([a, b, c, d, e, f, g, h]: [int16x8_t; 8]) -> [int16x8_t; 8] {
    let add = |a, b| vaddq_s16(a, b);
    let sub = |a, b| vsubq_s16(a, b);
    let one = |v| vshrq_n_s16::<1>(v);
    let two = |v| vshrq_n_s16::<2>(v);
    let (s0, s1, s2, s3) = (add(a, h), add(b, g), add(c, f), add(d, e));
    let (d0, d1, d2, d3) = (sub(a, h), sub(b, g), sub(c, f), sub(d, e));
    let (e0, e1, e2, e3) = (add(s0, s3), add(s1, s2), sub(s0, s3), sub(s1, s2));
    let o0 = add(add(d1, d2), add(d0, one(d0)));
    let o1 = sub(sub(d0, d3), add(d2, one(d2)));
    let o2 = sub(add(d0, d3), add(d1, one(d1)));
    let o3 = add(sub(d1, d2), add(d3, one(d3)));
    [
        add(e0, e1),
        add(o0, two(o3)),
        add(e2, one(e3)),
        add(o1, two(o2)),
        sub(e0, e1),
        sub(o2, two(o1)),
        sub(one(e2), e3),
        sub(two(o0), o3),
    ]
}

/// Eight lines of eight with lines and columns changed over.
#[inline]
#[target_feature(enable = "neon")]
fn turned([a, b, c, d, e, f, g, h]: [int16x8_t; 8]) -> [int16x8_t; 8] {
    let ((ab, ab2), (cd, cd2)) = (trade_1(a, b), trade_1(c, d));
    let ((ef, ef2), (gh, gh2)) = (trade_1(e, f), trade_1(g, h));
    let ((l0, l2), (l1, l3)) = (trade_2(ab, cd), trade_2(ab2, cd2));
    let ((r0, r2), (r1, r3)) = (trade_2(ef, gh), trade_2(ef2, gh2));
    let ((a, e), (b, f)) = (trade_4(l0, r0), trade_4(l1, r1));
    let ((c, g), (d, h)) = (trade_4(l2, r2), trade_4(l3, r3));
    [a, b, c, d, e, f, g, h]
}

#[inline]
#[target_feature(enable = "neon")]
fn forward_8x8_neon(r: &[[i16; 8]; 8]) -> [i16; 64] {
    let mut rows = [vdupq_n_s16(0); 8];
    for (row, r) in rows.iter_mut().zip(r) {
        *row = load(r);
    }
    let once = forward_8(turned(rows));
    let mut out = [0; 64];
    for (into, v) in out
        .as_chunks_mut::<8>()
        .0
        .iter_mut()
        .zip(forward_8(turned(once)))
    {
        store(into, v);
    }
    out
}

/// One pass of the 8x8 inverse transform, eight columns at once, as [`crate::transform`]'s
/// `inverse_8`.
#[inline]
#[target_feature(enable = "neon")]
fn inverse_8([d0, d1, d2, d3, d4, d5, d6, d7]: [int16x8_t; 8]) -> [int16x8_t; 8] {
    let add = |a, b| vaddq_s16(a, b);
    let sub = |a, b| vsubq_s16(a, b);
    let one = |v| vshrq_n_s16::<1>(v);
    let two = |v| vshrq_n_s16::<2>(v);
    let (a0, a4) = (add(d0, d4), sub(d0, d4));
    let (a2, a6) = (sub(one(d2), d6), add(d2, one(d6)));
    let (b0, b2, b4, b6) = (add(a0, a6), add(a4, a2), sub(a4, a2), sub(a0, a6));
    let a1 = sub(sub(d5, d3), add(d7, one(d7)));
    let a3 = sub(add(d1, d7), add(d3, one(d3)));
    let a5 = add(sub(d7, d1), add(d5, one(d5)));
    let a7 = add(add(d3, d5), add(d1, one(d1)));
    let (b1, b7) = (add(a1, two(a7)), sub(a7, two(a1)));
    let (b3, b5) = (add(a3, two(a5)), sub(two(a3), a5));
    [
        add(b0, b7),
        add(b2, b5),
        add(b4, b3),
        add(b6, b1),
        sub(b6, b1),
        sub(b4, b3),
        sub(b2, b5),
        sub(b0, b7),
    ]
}

#[inline]
#[target_feature(enable = "neon")]
fn add_8x8_neon(d: &[i32; 64], prediction: &[[u8; 8]; 8]) -> [[u8; 8]; 8] {
    let mut rows = [vdupq_n_s16(0); 8];
    for (row, d) in rows.iter_mut().zip(d.as_chunks::<8>().0) {
        *row = load(&d.map(|d| d as i16));
    }
    let sums = inverse_8(turned(inverse_8(turned(rows))));
    let mut out = [[0; 8]; 8];
    for ((out, sum), line) in out.iter_mut().zip(sums).zip(prediction) {
        let line = vmovl_u8(vcreate_u8(u64::from_le_bytes(*line)));
        let sum = vaddq_s16(vreinterpretq_s16_u16(line), vrshrq_n_s16::<6>(sum));
        *out = vget_lane_u64::<0>(vreinterpret_u64_u8(vqmovun_s16(sum))).to_le_bytes();
    }
    out
}

/// Eight magnitudes multiplied into 32 bits, rounded and shifted, and given back their signs.
#[inline]
#[target_feature(enable = "neon")]
fn levels_neon<const N: usize>(w: &[i16; N], by: &[i16; N], (round, bits): (i32, u32)) -> [i16; N] {
    // A shift left by a negative count shifts right.
    let (round, bits) = (vdupq_n_u32(round as u32), vdupq_n_s32(-(bits as i32)));
    let mut out = [0; N];
    let eights = w.as_chunks().0.iter().zip(by.as_chunks().0);
    for (out, (w, by)) in out.as_chunks_mut().0.iter_mut().zip(eights) {
        let (w, by) = (load(w), vreinterpretq_u16_s16(load(by)));
        let v = vreinterpretq_u16_s16(vabsq_s16(w));
        let four = |v: uint16x4_t, by: uint16x4_t| {
            vmovn_u32(vshlq_u32(vaddq_u32(vmull_u16(v, by), round), bits))
        };
        let v = vreinterpretq_s16_u16(vcombine_u16(
            four(vget_low_u16(v), vget_low_u16(by)),
            four(vget_high_u16(v), vget_high_u16(by)),
        ));
        store(out, vbslq_s16(vcltzq_s16(w), vnegq_s16(v), v));
    }
    out
}
