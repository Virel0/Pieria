//! The second pass of the eight-tap filter with NEON: eight columns at a time, each tap's
//! row times the tap added into two registers of 32-bit sums, which the compiler's code
//! for the twin makes of twice the instructions.

use std::arch::aarch64::{
    int16x8_t, uint16x8_t, vcombine_u16, vdup_n_u8, vdupq_n_s32, vdupq_n_u16, vget_low_s16,
    vld1_u8, vld1q_s16, vminq_u16, vmlal_high_n_s16, vmlal_n_s16, vmlal_u8, vmlsl_u8, vqmovn_u16,
    vqrshrun_n_s32, vreinterpretq_s16_u16, vrshrq_n_s16, vst1_u8, vst1q_s16, vst1q_u16,
};

use crate::simd::taps::{bytes, down_twin};

/// [`crate::simd::taps::down`] on aarch64, for widths that are multiples of 8.
pub(in crate::simd) fn down(
    input: &[i16],
    (w, h): (usize, usize),
    taps: &[i16; 8],
    max: u16,
    out: &mut [u16],
) {
    neon!(down_neon(input, (w, h), taps, max, out));
}

/// Eight values as a register.
#[inline]
#[target_feature(enable = "neon")]
fn load(v: &[i16; 8]) -> int16x8_t {
    // SAFETY: the array holds the 8 values read.
    unsafe { vld1q_s16(v.as_ptr()) }
}

/// [`crate::simd::taps::bytes::down`] on aarch64, for widths that are multiples of 8.
pub(in crate::simd) fn down_bytes(
    input: &[i16],
    (w, h): (usize, usize),
    taps: &[i16; 8],
    out: &mut [u8],
) {
    neon!(down_bytes_neon(input, (w, h), taps, out));
}

/// The eight rows of `input`, `w` wide, that the sums of output row `r` read, each cut to
/// the width once.
#[inline]
fn eight(input: &[i16], w: usize, r: usize) -> [&[i16]; 8] {
    let row = |t: usize| input.get((r + t) * w..).and_then(|v| v.get(..w));
    std::array::from_fn(|t| row(t).unwrap_or(&[]))
}

/// The sums of the eight columns from `8 x` on of `rows` times `taps`, the first and the
/// last of which are nothing, each rounded by 11
/// bits and held at 0 or more: a sum stays under 2^24, as the twin's does. None if a row
/// doesn't hold them.
#[inline]
#[target_feature(enable = "neon")]
fn sums(rows: &[&[i16]; 8], x: usize, taps: &[i16; 8]) -> Option<uint16x8_t> {
    let (mut low, mut high) = (vdupq_n_s32(0), vdupq_n_s32(0));
    // The first and the last tap are nothing.
    for (row, &tap) in rows.iter().zip(taps).skip(1).take(6) {
        let v = load(row.as_chunks::<8>().0.get(x)?);
        low = vmlal_n_s16(low, vget_low_s16(v), tap);
        high = vmlal_high_n_s16(high, v, tap);
    }
    Some(vcombine_u16(
        vqrshrun_n_s32::<11>(low),
        vqrshrun_n_s32::<11>(high),
    ))
}

/// [`crate::simd::taps::bytes::down`] with NEON: the sums of [`down_neon`], narrowed to
/// bytes, which holds them at 255 or less.
#[target_feature(enable = "neon")]
fn down_bytes_neon(input: &[i16], (w, h): (usize, usize), taps: &[i16; 8], out: &mut [u8]) {
    if w == 0 || w % 8 != 0 {
        return bytes::down_twin(input, (w, h), taps, out);
    }
    for (r, line) in out.chunks_mut(w).take(h).enumerate() {
        let rows = eight(input, w, r);
        for (x, o) in line.as_chunks_mut::<8>().0.iter_mut().enumerate() {
            let Some(made) = sums(&rows, x, taps) else {
                return;
            };
            // SAFETY: the array holds the 8 bytes written.
            unsafe { vst1_u8(o.as_mut_ptr(), vqmovn_u16(made)) };
        }
    }
}

/// [`crate::simd::taps::down`] with NEON; `max` is under 2^15.
#[target_feature(enable = "neon")]
fn down_neon(input: &[i16], (w, h): (usize, usize), taps: &[i16; 8], max: u16, out: &mut [u16]) {
    if w == 0 || w % 8 != 0 {
        return down_twin(input, (w, h), taps, max, out);
    }
    let most = vdupq_n_u16(max);
    for (r, line) in out.chunks_mut(w).take(h).enumerate() {
        let rows = eight(input, w, r);
        for (x, o) in line.as_chunks_mut::<8>().0.iter_mut().enumerate() {
            let Some(made) = sums(&rows, x, taps) else {
                return;
            };
            // SAFETY: the array holds the 8 values written.
            unsafe { vst1q_u16(o.as_mut_ptr(), vminq_u16(made, most)) };
        }
    }
}

/// [`crate::simd::taps::bytes::along`] on aarch64, for taps the vector code takes.
pub(in crate::simd) fn along_bytes(
    source: bytes::Source<'_>,
    size: (usize, usize),
    taps: &[i16; 8],
    out: &mut [i16],
) {
    neon!(along_bytes_neon(source, size, taps, out));
}

/// Eight outputs of the first pass from the bytes of `row` that count towards them, the
/// second of the first output's window on: each of the six middle taps' eight bytes times
/// half the tap, added or taken away in 16 bits without a sign, which wraps to the sum
/// with one, at most 255 · 128; then rounded by 2 bits. None if the row lacks a byte.
#[inline]
#[target_feature(enable = "neon")]
fn eight_along(row: &[u8], halves: &[i16; 6]) -> Option<int16x8_t> {
    let mut sum = vdupq_n_u16(0);
    for (k, &half) in halves.iter().enumerate() {
        let bytes = row.get(k..)?.first_chunk::<8>()?;
        // SAFETY: the array holds the 8 bytes read.
        let v = unsafe { vld1_u8(bytes.as_ptr()) };
        let by = vdup_n_u8(half.unsigned_abs() as u8);
        sum = if half < 0 {
            vmlsl_u8(sum, v, by)
        } else {
            vmlal_u8(sum, v, by)
        };
    }
    Some(vrshrq_n_s16::<2>(vreinterpretq_s16_u16(sum)))
}

/// [`crate::simd::taps::bytes::along`] with NEON, eight outputs at a time; what is left of
/// a row, and a row whose last outputs' bytes the slice lacks, one at a time.
#[target_feature(enable = "neon")]
fn along_bytes_neon(
    (samples, stride): bytes::Source<'_>,
    (w, rows): (usize, usize),
    taps: &[i16; 8],
    out: &mut [i16],
) {
    let [_, a, b, c, d, e, f, _] = taps.map(|t| t / 2);
    let halves = [a, b, c, d, e, f];
    for (line, row) in out.chunks_mut(w).zip(samples.chunks(stride)).take(rows) {
        let mut done = 0;
        for (i, part) in line.as_chunks_mut::<8>().0.iter_mut().enumerate() {
            let Some(made) = row.get(8 * i + 1..).and_then(|r| eight_along(r, &halves)) else {
                break;
            };
            // SAFETY: the array holds the 8 values written.
            unsafe { vst1q_s16(part.as_mut_ptr(), made) };
            done += 8;
        }
        let rest = line.iter_mut().zip(row.array_windows::<8>()).skip(done);
        for (o, v) in rest {
            let [_, v @ .., _] = v.map(i16::from);
            let sum: i16 = v.iter().zip(&halves).map(|(v, h)| v.wrapping_mul(*h)).sum();
            *o = sum.wrapping_add(2) >> 2;
        }
    }
}
