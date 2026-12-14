//! aarch64: NEON, which every aarch64 processor has; checked for at run time all the same.

use std::arch::aarch64::{
    int32x4_t, uint8x16_t, vaddq_s32, vcombine_s16, vcombine_u8, vdupq_n_s32, vdupq_n_u8,
    vget_high_u8, vget_low_u8, vld1_u8, vld1q_s32, vld1q_u8, vqmovn_s32, vqmovun_s16,
    vreinterpretq_s32_s64, vreinterpretq_s64_s32, vreinterpretq_u8_u16, vreinterpretq_u8_u32,
    vreinterpretq_u16_u8, vreinterpretq_u32_u8, vshrq_n_s32, vst1_u8, vst1q_u8, vsubq_s32,
    vtrn1q_s32, vtrn1q_s64, vtrn1q_u8, vtrn1q_u16, vtrn1q_u32, vtrn2q_s32, vtrn2q_s64, vtrn2q_u8,
    vtrn2q_u16, vtrn2q_u32,
};

mod deblock;

pub(super) use deblock::{chroma_edge, luma_edge};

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

/// [`super::idct4_add`] with NEON: the rows' pass on the transposed block (each lane a row),
/// the columns' pass on it transposed back, then rounded, added and narrowed with saturation.
#[inline]
#[target_feature(enable = "neon")]
fn idct4_add_neon(d: &[i32; 16], px: &[[u8; 4]; 4]) -> [[u8; 4]; 4] {
    let mut rows = [vdupq_n_s32(0); 4];
    for (reg, row) in rows.iter_mut().zip(d.as_chunks::<4>().0) {
        // SAFETY: the load reads the 4 numbers of an array of 4.
        *reg = unsafe { vld1q_s32(row.as_ptr()) };
    }
    let f = transpose4(idct4_pass(transpose4(rows)));
    let r = idct4_pass(f);
    let mut out = [[0u8; 4]; 4];
    for ((o, p), v) in out.iter_mut().zip(px).zip(r) {
        let p = [p[0], p[1], p[2], p[3]].map(i32::from);
        // SAFETY: the load reads the 4 numbers of an array of 4.
        let p = unsafe { vld1q_s32(p.as_ptr()) };
        let sum = vaddq_s32(vshrq_n_s32::<6>(vaddq_s32(v, vdupq_n_s32(32))), p);
        let narrow = vqmovun_s16(vcombine_s16(vqmovn_s32(sum), vqmovn_s32(sum)));
        let mut bytes = [0u8; 8];
        // SAFETY: the store writes the 8 bytes of an array of 8.
        unsafe { vst1_u8(bytes.as_mut_ptr(), narrow) };
        *o = [bytes[0], bytes[1], bytes[2], bytes[3]];
    }
    out
}
