//! Weighted prediction with NEON ([`crate::simd::put_mixed`]): the two predictions' samples
//! widened to 16 bits, each multiplied by its weight into 32-bit lanes and added. There is no
//! `unsafe` here but the call of the function compiled for NEON.

use std::arch::aarch64::{
    int16x4_t, int16x8_t, int32x4_t, uint8x8_t, vaddq_s32, vcombine_s16, vcombine_u8, vcreate_u8,
    vdup_n_s16, vdupq_n_s32, vget_high_s16, vget_high_u8, vget_lane_u64, vget_low_s16, vget_low_u8,
    vmlal_s16, vmovl_u8, vqmovn_s32, vqmovun_s16, vreinterpret_u64_u8, vreinterpretq_s16_u16,
    vshlq_s32,
};

use super::deblock::{bytes, reg};
use crate::simd::weighted::Mix;
use crate::simd::window::Window;

/// [`crate::simd::put_mixed`] on aarch64, for rows that lie in the plane.
#[inline(always)]
pub(in crate::simd) fn put_mixed<const W: usize, const P: usize>(
    to: &mut Window<'_, W, W>,
    rows: (&[[u8; P]; W], &[[u8; P]; W]),
    m: &Mix,
) {
    // SAFETY: `put_mixed_neon` needs NEON, which `has_neon` said the processor has before the
    // caller came here.
    unsafe { put_mixed_neon(to, rows, m) }
}

/// A [`Mix`] in registers: each weight, the rounding, the shift as a count to the left (so
/// negative), and the offset.
#[derive(Clone, Copy)]
struct Consts {
    w0: int16x4_t,
    w1: int16x4_t,
    round: int32x4_t,
    down: int32x4_t,
    offset: int32x4_t,
}

/// Eight samples of each prediction weighted. The eight results are 16-bit lanes, saturated,
/// which clipping to 8 bits after gives the same as clipping the 32-bit sums.
#[inline]
#[target_feature(enable = "neon")]
fn mix8(a: uint8x8_t, b: uint8x8_t, k: Consts) -> int16x8_t {
    let (a, b) = (
        vreinterpretq_s16_u16(vmovl_u8(a)),
        vreinterpretq_s16_u16(vmovl_u8(b)),
    );
    let half = |a: int16x4_t, b: int16x4_t| {
        let sums = vmlal_s16(vmlal_s16(k.round, a, k.w0), b, k.w1);
        // A shift left by a negative count is an arithmetic shift right.
        vaddq_s32(vshlq_s32(sums, k.down), k.offset)
    };
    vcombine_s16(
        vqmovn_s32(half(vget_low_s16(a), vget_low_s16(b))),
        vqmovn_s32(half(vget_high_s16(a), vget_high_s16(b))),
    )
}

/// The first `W` samples of a row, 8 at most, as a register, zeros after them: no more
/// is read than the block's own samples, which were stored `W` at a time.
#[inline]
#[target_feature(enable = "neon")]
fn low<const W: usize, const P: usize>(row: &[u8; P]) -> uint8x8_t {
    let mut bytes = [0u8; 8];
    for (d, &s) in bytes.iter_mut().zip(row).take(W) {
        *d = s;
    }
    vcreate_u8(u64::from_le_bytes(bytes))
}

/// [`crate::simd::put_mixed`] with NEON: a row of 16 as two halves of 8, a narrower one as
/// its samples and zeros.
#[inline]
#[target_feature(enable = "neon")]
fn put_mixed_neon<const W: usize, const P: usize>(
    to: &mut Window<'_, W, W>,
    (rows0, rows1): (&[[u8; P]; W], &[[u8; P]; W]),
    m: &Mix,
) {
    let [w0, w1] = m.w;
    let k = Consts {
        w0: vdup_n_s16(w0),
        w1: vdup_n_s16(w1),
        round: vdupq_n_s32(m.round),
        down: vdupq_n_s32(-(m.shift as i32)),
        offset: vdupq_n_s32(m.offset),
    };
    for (i, (r0, r1)) in rows0.iter().zip(rows1).enumerate() {
        if let (Some(a), Some(b)) = (r0.first_chunk::<16>(), r1.first_chunk::<16>())
            && W == 16
        {
            let (a, b) = (reg(a), reg(b));
            let low = mix8(vget_low_u8(a), vget_low_u8(b), k);
            let high = mix8(vget_high_u8(a), vget_high_u8(b), k);
            to.put(
                i,
                0,
                bytes(vcombine_u8(vqmovun_s16(low), vqmovun_s16(high))),
            );
        } else {
            let sums = vqmovun_s16(mix8(low::<W, P>(r0), low::<W, P>(r1), k));
            let out = vget_lane_u64::<0>(vreinterpret_u64_u8(sums)).to_le_bytes();
            if let Some(samples) = out.first_chunk::<W>() {
                to.put(i, 0, *samples);
            }
        }
    }
}
