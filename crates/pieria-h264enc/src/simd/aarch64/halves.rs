//! The samples at half places around a block, with NEON.

use std::arch::aarch64::{
    int16x4_t, int16x8_t, uint8x8_t, uint16x4_t, vaddl_u8, vaddq_s16, vaddw_s16, vcombine_u16,
    vdup_n_u8, vdupq_n_s16, vextq_u8, vget_high_s16, vget_low_s16, vget_low_u8, vmlaq_n_s16,
    vmlsl_n_s16, vmlsq_n_s16, vmull_n_s16, vqmovn_u16, vqrshrun_n_s16, vqrshrun_n_s32,
    vreinterpretq_s16_u16, vst1_u8,
};

use super::{load_8, load_16};
use crate::interp::{Half, Line, Plane, TAKEN};

/// [`crate::simd::half`] on aarch64.
#[inline(always)]
pub(in crate::simd) fn half(
    half: Half,
    lines: &[Line<'_>],
    (first, columns): (usize, usize),
    out: &mut Plane,
) {
    neon!(half_neon(half, lines, (first, columns), out));
}

/// Eight columns at a time, two more by the last eight, which overlap the ones before; they go
/// to `out` from column `first` on.
#[target_feature(enable = "neon")]
fn half_neon(half: Half, lines: &[Line<'_>], (first, columns): (usize, usize), out: &mut Plane) {
    let last = (!columns.is_multiple_of(8)).then(|| columns - 8);
    for x in (0..columns / 8).map(|x| 8 * x).chain(last) {
        match half {
            Half::Across => {
                for (out, line) in out.iter_mut().zip(lines.iter().skip(2)) {
                    store(out, first + x, vqrshrun_n_s16::<5>(sums(line, x)));
                }
            }
            Half::Down => {
                let mut rows = [vdup_n_u8(0); TAKEN];
                for (row, line) in rows.iter_mut().zip(lines) {
                    *row = load_8(*line, x + 2);
                }
                let held = rows.get(..lines.len()).unwrap_or_default();
                for (out, six) in out.iter_mut().zip(held.windows(6)) {
                    if let Some(six) = six.first_chunk::<6>() {
                        store(out, first + x, vqrshrun_n_s16::<5>(taps(*six)));
                    }
                }
            }
            Half::Centre => {
                let mut rows = [vdupq_n_s16(0); TAKEN];
                for (row, line) in rows.iter_mut().zip(lines) {
                    *row = sums(line, x);
                }
                let held = rows.get(..lines.len()).unwrap_or_default();
                for (out, six) in out.iter_mut().zip(held.windows(6)) {
                    if let Some(six) = six.first_chunk::<6>() {
                        store(out, first + x, centre(*six));
                    }
                }
            }
        }
    }
}

/// The 6-tap sums across `line` of the 8 samples from column `x + 2` on.
#[inline]
#[target_feature(enable = "neon")]
fn sums(line: Line<'_>, x: usize) -> int16x8_t {
    let v = load_16(line, x);
    taps([
        vget_low_u8(v),
        vget_low_u8(vextq_u8::<1>(v, v)),
        vget_low_u8(vextq_u8::<2>(v, v)),
        vget_low_u8(vextq_u8::<3>(v, v)),
        vget_low_u8(vextq_u8::<4>(v, v)),
        vget_low_u8(vextq_u8::<5>(v, v)),
    ])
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
