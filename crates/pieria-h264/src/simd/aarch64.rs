//! aarch64: NEON, which every aarch64 processor has; checked for at run time all the same.

use std::arch::aarch64::{
    int32x4_t, uint8x16_t, vaddq_s32, vcombine_s16, vcombine_u8, vcreate_u8, vdupq_n_s32,
    vdupq_n_u8, vget_high_u8, vget_low_u8, vld1_u8, vld1q_s32, vld1q_u8, vmovl_u8, vqaddq_s16,
    vqmovn_s32, vqmovun_s16, vreinterpretq_s16_u16, vreinterpretq_s32_s64, vreinterpretq_s64_s32,
    vreinterpretq_u8_u16, vreinterpretq_u8_u32, vreinterpretq_u16_u8, vreinterpretq_u32_u8,
    vshrq_n_s32, vst1_u8, vst1q_u8, vsubq_s32, vtrn1q_s32, vtrn1q_s64, vtrn1q_u8, vtrn1q_u16,
    vtrn1q_u32, vtrn2q_s32, vtrn2q_s64, vtrn2q_u8, vtrn2q_u16, vtrn2q_u32,
};

mod across;
mod along;
mod deblock;
mod mc;
mod weighted;

pub(super) use across::{chroma_across, luma_across};
pub(super) use along::{chroma_along, luma_along};
pub(super) use deblock::{chroma_edge, luma_edge};
pub(super) use mc::{average, chroma_bilinear, luma_centre, luma_horizontal, luma_vertical};
pub(super) use weighted::put_mixed;

/// Whether the processor has NEON.
pub(super) fn has_neon() -> bool {
    std::arch::is_aarch64_feature_detected!("neon")
}

/// Transposes two 8x8 blocks of bytes at once, one in each half of the 8 registers: register
/// `i`'s byte `k` of each half becomes register `k`'s byte `i` of that half. Three rounds of
/// transposing 2x2 blocks, of bytes, pairs of bytes and fours of bytes.
#[inline]
#[target_feature(enable = "neon")]
fn transpose(a: [uint8x16_t; 8]) -> [uint8x16_t; 8] {
    let [a0, a1, a2, a3, a4, a5, a6, a7] = a;
    let (b0, b1) = (vtrn1q_u8(a0, a1), vtrn2q_u8(a0, a1));
    let (b2, b3) = (vtrn1q_u8(a2, a3), vtrn2q_u8(a2, a3));
    let (b4, b5) = (vtrn1q_u8(a4, a5), vtrn2q_u8(a4, a5));
    let (b6, b7) = (vtrn1q_u8(a6, a7), vtrn2q_u8(a6, a7));
    let h = vreinterpretq_u16_u8;
    let (c0, c2) = (vtrn1q_u16(h(b0), h(b2)), vtrn2q_u16(h(b0), h(b2)));
    let (c1, c3) = (vtrn1q_u16(h(b1), h(b3)), vtrn2q_u16(h(b1), h(b3)));
    let (c4, c6) = (vtrn1q_u16(h(b4), h(b6)), vtrn2q_u16(h(b4), h(b6)));
    let (c5, c7) = (vtrn1q_u16(h(b5), h(b7)), vtrn2q_u16(h(b5), h(b7)));
    let w = |x| vreinterpretq_u32_u8(vreinterpretq_u8_u16(x));
    let b = vreinterpretq_u8_u32;
    [
        b(vtrn1q_u32(w(c0), w(c4))),
        b(vtrn1q_u32(w(c1), w(c5))),
        b(vtrn1q_u32(w(c2), w(c6))),
        b(vtrn1q_u32(w(c3), w(c7))),
        b(vtrn2q_u32(w(c0), w(c4))),
        b(vtrn2q_u32(w(c1), w(c5))),
        b(vtrn2q_u32(w(c2), w(c6))),
        b(vtrn2q_u32(w(c3), w(c7))),
    ]
}

/// [`super::rows_to_lanes`] on aarch64.
#[inline(always)]
pub(super) fn rows_to_lanes(rows: &[[u8; 8]; 16]) -> [[u8; 16]; 8] {
    // SAFETY: `rows_to_lanes_neon` needs NEON, which `has_neon` said the processor has before
    // the caller came here.
    unsafe { rows_to_lanes_neon(rows) }
}

/// [`super::rows_to_lanes`] with NEON: rows `i` and `i + 8` share a register, so one 8x8
/// transpose of both halves gives each lane's 16 lines.
#[inline]
#[target_feature(enable = "neon")]
fn rows_to_lanes_neon(rows: &[[u8; 8]; 16]) -> [[u8; 16]; 8] {
    let (top, bottom) = rows.split_at(8);
    let mut regs = [vdupq_n_u8(0); 8];
    for ((reg, t), b) in regs.iter_mut().zip(top).zip(bottom) {
        // SAFETY: each load reads the 8 bytes of an array of 8.
        *reg = unsafe { vcombine_u8(vld1_u8(t.as_ptr()), vld1_u8(b.as_ptr())) };
    }
    let mut lanes = [[0u8; 16]; 8];
    for (lane, reg) in lanes.iter_mut().zip(transpose(regs)) {
        // SAFETY: the store writes the 16 bytes of an array of 16.
        unsafe { vst1q_u8(lane.as_mut_ptr(), reg) };
    }
    lanes
}

/// [`super::lanes_to_rows`] on aarch64.
#[inline(always)]
pub(super) fn lanes_to_rows(lanes: &[[u8; 16]; 8]) -> [[u8; 8]; 16] {
    // SAFETY: as for `rows_to_lanes`.
    unsafe { lanes_to_rows_neon(lanes) }
}

/// [`super::lanes_to_rows`] with NEON: the same transpose undoes itself.
#[inline]
#[target_feature(enable = "neon")]
fn lanes_to_rows_neon(lanes: &[[u8; 16]; 8]) -> [[u8; 8]; 16] {
    let mut regs = [vdupq_n_u8(0); 8];
    for (reg, lane) in regs.iter_mut().zip(lanes) {
        // SAFETY: the load reads the 16 bytes of an array of 16.
        *reg = unsafe { vld1q_u8(lane.as_ptr()) };
    }
    let mut rows = [[0u8; 8]; 16];
    let (top, bottom) = rows.split_at_mut(8);
    for ((t, b), reg) in top.iter_mut().zip(bottom.iter_mut()).zip(transpose(regs)) {
        // SAFETY: each store writes the 8 bytes of an array of 8.
        unsafe {
            vst1_u8(t.as_mut_ptr(), vget_low_u8(reg));
            vst1_u8(b.as_mut_ptr(), vget_high_u8(reg));
        }
    }
    rows
}

/// [`super::idct4_add`] on aarch64.
pub(super) fn idct4_add(d: &[i32; 16], px: &[[u8; 4]; 4]) -> [[u8; 4]; 4] {
    // SAFETY: as for `rows_to_lanes`.
    unsafe { idct4_add_neon(d, px) }
}

/// One pass of the 4x4 inverse transform (8-338 to 8-345) on four vectors, lane by lane.
#[inline]
#[target_feature(enable = "neon")]
fn idct4_pass(v: [int32x4_t; 4]) -> [int32x4_t; 4] {
    let [d0, d1, d2, d3] = v;
    let e0 = vaddq_s32(d0, d2);
    let e1 = vsubq_s32(d0, d2);
    let e2 = vsubq_s32(vshrq_n_s32::<1>(d1), d3);
    let e3 = vaddq_s32(d1, vshrq_n_s32::<1>(d3));
    [
        vaddq_s32(e0, e3),
        vaddq_s32(e1, e2),
        vsubq_s32(e1, e2),
        vsubq_s32(e0, e3),
    ]
}

/// Transposes a 4x4 block of 32-bit numbers held a row a vector.
#[inline]
#[target_feature(enable = "neon")]
fn transpose4(v: [int32x4_t; 4]) -> [int32x4_t; 4] {
    let [a, b, c, d] = v;
    let (ab0, ab1) = (vtrn1q_s32(a, b), vtrn2q_s32(a, b));
    let (cd0, cd1) = (vtrn1q_s32(c, d), vtrn2q_s32(c, d));
    let w = vreinterpretq_s64_s32;
    let n = vreinterpretq_s32_s64;
    [
        n(vtrn1q_s64(w(ab0), w(cd0))),
        n(vtrn1q_s64(w(ab1), w(cd1))),
        n(vtrn2q_s64(w(ab0), w(cd0))),
        n(vtrn2q_s64(w(ab1), w(cd1))),
    ]
}

/// The 4x4 inverse transform (8.5.12.2), its rows rounded and shifted: the rows' pass on the
/// transposed block (each lane a row), then the columns' pass on it transposed back.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn idct4(d: &[i32; 16]) -> [int32x4_t; 4] {
    let mut rows = [vdupq_n_s32(0); 4];
    for (reg, row) in rows.iter_mut().zip(d.as_chunks::<4>().0) {
        // SAFETY: the load reads the 4 numbers of an array of 4.
        *reg = unsafe { vld1q_s32(row.as_ptr()) };
    }
    let f = transpose4(idct4_pass(transpose4(rows)));
    let round = vdupq_n_s32(32);
    idct4_pass(f).map(|v| vshrq_n_s32::<6>(vaddq_s32(v, round)))
}

/// [`super::idct4_add`] with NEON. The residual is narrowed to 16 bits
/// with saturation and added to the samples with saturation, two rows to a vector, and the
/// sums narrowed to bytes with saturation. That clips as the twin does: a residual past 16
/// bits stays past the samples' range whatever sample is added to it. The samples go from
/// their rows to the vectors through registers, and the block comes back in one store.
#[inline]
#[target_feature(enable = "neon")]
fn idct4_add_neon(d: &[i32; 16], px: &[[u8; 4]; 4]) -> [[u8; 4]; 4] {
    let [r0, r1, r2, r3] = idct4(d).map(|v| vqmovn_s32(v));
    // Two rows of samples, each a 32-bit number, as eight 16-bit lanes.
    let widen = |a: &[u8; 4], b: &[u8; 4]| {
        let pair = u64::from(u32::from_le_bytes(*a)) | u64::from(u32::from_le_bytes(*b)) << 32;
        vreinterpretq_s16_u16(vmovl_u8(vcreate_u8(pair)))
    };
    let [p0, p1, p2, p3] = px;
    let upper = vqaddq_s16(vcombine_s16(r0, r1), widen(p0, p1));
    let lower = vqaddq_s16(vcombine_s16(r2, r3), widen(p2, p3));
    let mut out = [0u8; 16];
    // SAFETY: the store writes the 16 bytes of an array of 16.
    unsafe {
        vst1q_u8(
            out.as_mut_ptr(),
            vcombine_u8(vqmovun_s16(upper), vqmovun_s16(lower)),
        )
    };
    let (rows, _) = out.as_chunks::<4>();
    std::array::from_fn(|y| rows.get(y).copied().unwrap_or_default())
}

/// [`super::idct8_add`] on aarch64.
pub(super) fn idct8_add(d: &[i32; 64], px: &[[u8; 8]; 8]) -> [[u8; 8]; 8] {
    // SAFETY: as for `rows_to_lanes`.
    unsafe { idct8_add_neon(d, px) }
}

/// One pass of the 8x8 inverse transform (8-326 to 8-357, as `transform::idct8`) on eight
/// vectors, lane by lane.
#[inline]
#[target_feature(enable = "neon")]
fn idct8_pass(v: [int32x4_t; 8]) -> [int32x4_t; 8] {
    let [d0, d1, d2, d3, d4, d5, d6, d7] = v;
    let (add, sub) = (vaddq_s32, vsubq_s32);
    let half = |x| vshrq_n_s32::<1>(x);
    let quarter = |x| vshrq_n_s32::<2>(x);
    let a0 = add(d0, d4);
    let a4 = sub(d0, d4);
    let a2 = sub(half(d2), d6);
    let a6 = add(d2, half(d6));
    let (b0, b2, b4, b6) = (add(a0, a6), add(a4, a2), sub(a4, a2), sub(a0, a6));
    let a1 = sub(sub(sub(d5, d3), d7), half(d7));
    let a3 = sub(sub(add(d1, d7), d3), half(d3));
    let a5 = add(add(sub(d7, d1), d5), half(d5));
    let a7 = add(add(add(d3, d5), d1), half(d1));
    let b1 = add(a1, quarter(a7));
    let b7 = sub(a7, quarter(a1));
    let b3 = add(a3, quarter(a5));
    let b5 = sub(quarter(a3), a5);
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

/// The 8x8 inverse transform (8.5.13.2), rounded and shifted: columns 0 to 3 of each row, then
/// columns 4 to 7. A row's eight values are in two vectors; the block's 4x4 quarters are
/// transposed so that the rows' pass has a row in each lane, then transposed back so that the
/// columns' pass has a column in each lane.
/// Compiled for each depth `BITS`, though none uses it, so that each has one caller to be inlined
/// into: `inline(always)` can't go with `target_feature`.
#[inline]
#[target_feature(enable = "neon")]
pub(super) fn idct8<const BITS: u32>(d: &[i32; 64]) -> ([int32x4_t; 8], [int32x4_t; 8]) {
    let mut left = [vdupq_n_s32(0); 8];
    let mut right = [vdupq_n_s32(0); 8];
    for ((l, r), row) in left
        .iter_mut()
        .zip(right.iter_mut())
        .zip(d.as_chunks::<8>().0)
    {
        let (a, b) = row.split_at(4);
        // SAFETY: each load reads 4 numbers of a half of an array of 8, 4 long.
        unsafe {
            *l = vld1q_s32(a.as_ptr());
            *r = vld1q_s32(b.as_ptr());
        }
    }
    let [l0, l1, l2, l3, l4, l5, l6, l7] = left;
    let [r0, r1, r2, r3, r4, r5, r6, r7] = right;
    // Element k of rows 0 to 3, then of rows 4 to 7.
    let [a0, a1, a2, a3] = transpose4([l0, l1, l2, l3]);
    let [b0, b1, b2, b3] = transpose4([r0, r1, r2, r3]);
    let [c0, c1, c2, c3] = transpose4([l4, l5, l6, l7]);
    let [e0, e1, e2, e3] = transpose4([r4, r5, r6, r7]);
    let [t0, t1, t2, t3, t4, t5, t6, t7] = idct8_pass([a0, a1, a2, a3, b0, b1, b2, b3]);
    let [u0, u1, u2, u3, u4, u5, u6, u7] = idct8_pass([c0, c1, c2, c3, e0, e1, e2, e3]);
    // Row y's columns 0 to 3, then its columns 4 to 7.
    let [g0, g1, g2, g3] = transpose4([t0, t1, t2, t3]);
    let [g4, g5, g6, g7] = transpose4([u0, u1, u2, u3]);
    let [k0, k1, k2, k3] = transpose4([t4, t5, t6, t7]);
    let [k4, k5, k6, k7] = transpose4([u4, u5, u6, u7]);
    let round = |v| vshrq_n_s32::<6>(vaddq_s32(v, vdupq_n_s32(32)));
    (
        idct8_pass([g0, g1, g2, g3, g4, g5, g6, g7]).map(round),
        idct8_pass([k0, k1, k2, k3, k4, k5, k6, k7]).map(round),
    )
}

/// [`super::idct8_add`] with NEON: the residual added and narrowed with saturation.
#[inline]
#[target_feature(enable = "neon")]
fn idct8_add_neon(d: &[i32; 64], px: &[[u8; 8]; 8]) -> [[u8; 8]; 8] {
    let (lo, hi) = idct8::<8>(d);
    let mut out = [[0u8; 8]; 8];
    for (((o, p), l), h) in out.iter_mut().zip(px).zip(lo).zip(hi) {
        let wide = p.map(i32::from);
        let (pa, pb) = wide.split_at(4);
        // SAFETY: each load reads 4 numbers of a half of an array of 8, 4 long.
        let (pa, pb) = unsafe { (vld1q_s32(pa.as_ptr()), vld1q_s32(pb.as_ptr())) };
        let sa = vaddq_s32(l, pa);
        let sb = vaddq_s32(h, pb);
        let narrow = vqmovun_s16(vcombine_s16(vqmovn_s32(sa), vqmovn_s32(sb)));
        // SAFETY: the store writes the 8 bytes of an array of 8.
        unsafe { vst1_u8(o.as_mut_ptr(), narrow) };
    }
    out
}
