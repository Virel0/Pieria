//! The samples at half places around a block, with NEON.

use std::arch::aarch64::{
    int16x4_t, int16x8_t, uint8x8_t, uint16x4_t, vaddl_u8, vaddq_s16, vaddw_s16, vcombine_u16,
    vdup_n_u8, vdupq_n_s16, vextq_u8, vget_high_s16, vget_low_s16, vget_low_u8, vmlaq_n_s16,
    vmlsl_n_s16, vmlsq_n_s16, vmull_n_s16, vqmovn_u16, vqrshrun_n_s16, vqrshrun_n_s32,
    vreinterpretq_s16_u16, vst1_u8,
};

use super::load_16;
use crate::interp::{Halves, Lines};

/// [`crate::interp::fill`] on aarch64.
#[inline(always)]
pub(in crate::simd) fn halves(lines: &Lines, size: (usize, usize), out: &mut Halves) {
    neon!(halves_neon(lines, size, out));
}

/// Eight columns at a time, those of the last eight overlapping the ones before.
#[target_feature(enable = "neon")]
fn halves_neon(lines: &Lines, (width, height): (usize, usize), out: &mut Halves) {
    column(lines, 0, height, out);
    if width > 8 {
        column(lines, 8, height, out);
    }
    column(lines, width - 6, height, out);
}

/// The 6-tap sums (8-241) of 8 lanes of samples.
#[inline]
#[target_feature(enable = "neon")]
fn taps([a, b, c, d, e, f]: [uint8x8_t; 6]) -> int16x8_t {
    let sum = |x, y| vreinterpretq_s16_u16(vaddl_u8(x, y));
    vmlsq_n_s16(vmlaq_n_s16(sum(a, f), sum(c, d), 20), sum(b, e), 5)
}

/// The sums' own 6-tap sums, rounded and clipped to 8 bits (8-247). Two of them fit 16 bits.
#[inline]
#[target_feature(enable = "neon")]
fn centre([a, b, c, d, e, f]: [int16x8_t; 6]) -> uint8x8_t {
    let (far, near, middle) = (vaddq_s16(a, f), vaddq_s16(b, e), vaddq_s16(c, d));
    let half = |far: int16x4_t, near: int16x4_t, middle: int16x4_t| -> uint16x4_t {
        let sum = vmlsl_n_s16(vmull_n_s16(middle, 20), near, 5);
        vqrshrun_n_s32::<10>(vaddw_s16(sum, far))
    };
    let low = half(vget_low_s16(far), vget_low_s16(near), vget_low_s16(middle));
    let high = half(
        vget_high_s16(far),
        vget_high_s16(near),
        vget_high_s16(middle),
    );
    vqmovn_u16(vcombine_u16(low, high))
}

/// Stores `v` in `row` from column `x` on.
#[inline]
#[target_feature(enable = "neon")]
fn store(row: &mut [u8], x: usize, v: uint8x8_t) {
    if let Some(s) = row.get_mut(x..).and_then(<[u8]>::first_chunk_mut::<8>) {
        // SAFETY: the array holds the 8 bytes written.
        unsafe { vst1_u8(s.as_mut_ptr(), v) };
    }
}

/// Columns `x` to `x + 7` of every plane.
#[inline]
#[target_feature(enable = "neon")]
fn column(lines: &Lines, x: usize, height: usize, out: &mut Halves) {
    // Six lines' samples and sums across, the oldest first.
    let mut rows = [vdup_n_u8(0); 6];
    let mut sums = [vdupq_n_s16(0); 6];
    let mut next = |line: &[u8; 32]| {
        let v = load_16(line, x);
        let sum = taps([
            vget_low_u8(v),
            vget_low_u8(vextq_u8::<1>(v, v)),
            vget_low_u8(vextq_u8::<2>(v, v)),
            vget_low_u8(vextq_u8::<3>(v, v)),
            vget_low_u8(vextq_u8::<4>(v, v)),
            vget_low_u8(vextq_u8::<5>(v, v)),
        ]);
        let [_, a, b, c, d, e] = rows;
        rows = [a, b, c, d, e, vget_low_u8(vextq_u8::<2>(v, v))];
        let [_, a, b, c, d, e] = sums;
        sums = [a, b, c, d, e, sum];
        (rows, sums)
    };
    let (before, rest) = lines.split_at(5);
    for line in before {
        next(line);
    }
    let whole = out.whole.iter_mut().zip(&mut out.across);
    let half = out.down.iter_mut().zip(&mut out.centre);
    let planes = whole.zip(half).take(height + 2);
    for (((whole, across), (down, middle)), line) in planes.zip(rest) {
        let (rows, sums) = next(line);
        let ([_, _, row, ..], [_, _, sum, ..]) = (rows, sums);
        store(whole, x, row);
        store(across, x, vqrshrun_n_s16::<5>(sum));
        store(down, x, vqrshrun_n_s16::<5>(taps(rows)));
        store(middle, x, centre(sums));
    }
}
