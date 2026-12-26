//! aarch64: NEON, checked for at run time.

use std::arch::aarch64::{
    int16x8_t, int32x4_t, vaddq_s32, vcombine_s16, vdupq_n_s16, vdupq_n_s32, vget_low_s16, vld1_u8,
    vld1q_s16, vld1q_u8, vmlal_high_n_s16, vmlal_high_s16, vmlal_n_s16, vmlal_s16, vmovl_u8,
    vpaddq_s32, vqmovn_s32, vqmovun_s16, vqshrn_high_n_s32, vqshrn_n_s32, vqtbl1q_u8,
    vreinterpretq_s16_u8, vreinterpretq_s16_u16, vreinterpretq_u8_s16, vreinterpretq_u16_u8,
    vshlq_s32, vshrq_n_u16, vst1_u8, vst1q_s16,
};

use crate::plain::{self, Mix};
use crate::taps::{Four, MOST, PAD, PAIRS, Taps};

/// Calls a function compiled for NEON.
macro_rules! checked {
    ($call:expr) => {
        // SAFETY: `super` calls this only when matching a `Level` of NEON, which only
        // `super::level` and `super::sets` make, after `is_aarch64_feature_detected!("neon")`
        // said the processor has it; the function called needs nothing else.
        unsafe { $call }
    };
}

/// [`plain::down`].
pub(super) fn down(rows: &[&[u8]], weights: &[i16], deep: bool, out: &mut [i16]) {
    match deep {
        false => checked!(down_with::<false>(rows, weights, out)),
        true => checked!(down_with::<true>(rows, weights, out)),
    }
}

/// [`plain::across`].
pub(super) fn across(row: &[i16], taps: &Taps, bias: i32, out: &mut [u8]) {
    checked!(across_eight(row, taps, bias, out));
}

/// [`plain::across_deep`].
pub(super) fn across_deep(row: &[i16], taps: &Taps, out: &mut [i16]) {
    checked!(across_fourteen(row, taps, out));
}

/// [`plain::mix`].
pub(super) fn mix(rows: [&[i16]; 3], by: &Mix, out: &mut [u8]) {
    checked!(mix_with(rows, by, out));
}

/// Eight samples of `row` from the one at `x` on, in 16 bits each: zeros where it doesn't hold
/// them.
#[inline]
#[target_feature(enable = "neon")]
fn samples<const DEEP: bool>(row: &[u8], x: usize) -> int16x8_t {
    if DEEP {
        return match row.get(2 * x..).and_then(<[u8]>::first_chunk::<16>) {
            Some(s) => {
                // SAFETY: the array holds the 16 bytes read.
                let s = vreinterpretq_u16_u8(unsafe { vld1q_u8(s.as_ptr()) });
                vreinterpretq_s16_u16(vshrq_n_u16::<6>(s))
            }
            None => vdupq_n_s16(0),
        };
    }
    match row.get(x..).and_then(<[u8]>::first_chunk::<8>) {
        // SAFETY: the array holds the 8 bytes read.
        Some(s) => vreinterpretq_s16_u16(vmovl_u8(unsafe { vld1_u8(s.as_ptr()) })),
        None => vdupq_n_s16(0),
    }
}

/// Eight values of `row` from the one at `x` on, zeros where it doesn't hold them.
#[inline]
#[target_feature(enable = "neon")]
fn eight(row: &[i16], x: usize) -> int16x8_t {
    match row.get(x..).and_then(<[i16]>::first_chunk::<8>) {
        // SAFETY: the array holds the 16 bytes read.
        Some(s) => unsafe { vld1q_s16(s.as_ptr()) },
        None => vdupq_n_s16(0),
    }
}

#[target_feature(enable = "neon")]
fn down_with<const DEEP: bool>(rows: &[&[u8]], weights: &[i16], out: &mut [i16]) {
    // The usual numbers of rows each in a loop of its own.
    match rows.len() {
        2 => down_of::<DEEP, 2>(rows, weights, out),
        4 => down_of::<DEEP, 4>(rows, weights, out),
        6 => down_of::<DEEP, 6>(rows, weights, out),
        8 => down_of::<DEEP, 8>(rows, weights, out),
        _ => down_of::<DEEP, MOST>(rows, weights, out),
    }
}

/// [`plain::down`] of at most `N` rows.
#[target_feature(enable = "neon")]
fn down_of<const DEEP: bool, const N: usize>(rows: &[&[u8]], weights: &[i16], out: &mut [i16]) {
    let shift = if DEEP { plain::DOWN[1] } else { plain::DOWN[0] };
    let (half, drop) = (vdupq_n_s32(1 << (shift - 1)), vdupq_n_s32(-shift));
    let mut taps = [(&[][..], 0); N];
    for (tap, (row, by)) in taps.iter_mut().zip(rows.iter().zip(weights)) {
        *tap = (*row, *by);
    }
    let taps = taps.get(..rows.len()).unwrap_or(&taps);
    let (blocks, rest) = out.as_chunks_mut::<8>();
    let done = 8 * blocks.len();
    for (n, block) in blocks.iter_mut().enumerate() {
        let (mut low, mut high) = (half, half);
        for (row, by) in taps {
            let row = samples::<DEEP>(row, 8 * n);
            low = vmlal_n_s16(low, vget_low_s16(row), *by);
            high = vmlal_high_n_s16(high, row, *by);
        }
        let [low, high] = [low, high].map(|s| vqmovn_s32(vshlq_s32(s, drop)));
        // SAFETY: the array has the 16 bytes written.
        unsafe { vst1q_s16(block.as_mut_ptr(), vcombine_s16(low, high)) };
    }
    if !rest.is_empty() {
        plain::down(done, rows, weights, DEEP, out);
    }
}

#[target_feature(enable = "neon")]
fn across_eight(row: &[i16], taps: &Taps, bias: i32, out: &mut [u8]) {
    let (blocks, rest) = out.as_chunks_mut::<8>();
    let done = 8 * blocks.len();
    across_with(row, taps, bias, blocks, |block, sums| store(block, sums));
    if !rest.is_empty() {
        plain::across(done, row, taps, bias, out);
    }
}

#[target_feature(enable = "neon")]
fn across_fourteen(row: &[i16], taps: &Taps, out: &mut [i16]) {
    let (blocks, rest) = out.as_chunks_mut::<8>();
    let done = 8 * blocks.len();
    across_with(row, taps, plain::ONE / 2, blocks, |block, [low, high]| {
        let row =
            vqshrn_high_n_s32::<{ plain::SAMPLE }>(vqshrn_n_s32::<{ plain::SAMPLE }>(low), high);
        // SAFETY: the array has the 16 bytes written.
        unsafe { vst1q_s16(block.as_mut_ptr(), row) };
    });
    if !rest.is_empty() {
        plain::across_deep(done, row, taps, out);
    }
}

/// Puts the sums of each eight output samples, `bias` added, in `blocks` with `put`.
#[inline]
#[target_feature(enable = "neon")]
fn across_with<T>(
    row: &[i16],
    taps: &Taps,
    bias: i32,
    blocks: &mut [[T; 8]],
    put: impl Fn(&mut [T; 8], [int32x4_t; 2]),
) {
    let bias_4 = vdupq_n_s32(bias);
    if taps.each() == 1 {
        let by = taps.at(0).1.first().copied().unwrap_or(0);
        for (n, block) in blocks.iter_mut().enumerate() {
            let v = eight(row, PAD + 8 * n);
            let low = vmlal_n_s16(bias_4, vget_low_s16(v), by);
            put(block, [low, vmlal_high_n_s16(bias_4, v, by)]);
        }
    } else if !taps.fours().is_empty() {
        let (pairs, _) = taps.fours().as_chunks::<2>();
        for (block, fours) in blocks.iter_mut().zip(pairs) {
            let sums = match taps.each() {
                2 => fours.each_ref().map(|f| close::<1>(row, f)),
                4 => fours.each_ref().map(|f| close::<2>(row, f)),
                6 => fours.each_ref().map(|f| close::<3>(row, f)),
                _ => fours.each_ref().map(|f| close::<PAIRS>(row, f)),
            };
            put(block, sums.map(|s| vaddq_s32(s, bias_4)));
        }
    } else {
        let mut each = taps.padded();
        for block in blocks {
            let low = vaddq_s32(four(row, &mut each), bias_4);
            put(block, [low, vaddq_s32(four(row, &mut each), bias_4)]);
        }
    }
}

#[target_feature(enable = "neon")]
fn mix_with(rows: [&[i16]; 3], by: &Mix, out: &mut [u8]) {
    let (blocks, rest) = out.as_chunks_mut::<8>();
    let done = 8 * blocks.len();
    let bias = vdupq_n_s32(by.bias);
    for (n, block) in blocks.iter_mut().enumerate() {
        let (mut low, mut high) = (bias, bias);
        for (row, by) in rows.into_iter().zip(by.by) {
            let row = eight(row, 8 * n);
            low = vmlal_n_s16(low, vget_low_s16(row), by);
            high = vmlal_high_n_s16(high, row, by);
        }
        store(block, [low, high]);
    }
    if !rest.is_empty() {
        plain::mix(done, rows, by, out);
    }
}

/// Eight sums, shifted and held to 8 bits, into `block`.
#[inline]
#[target_feature(enable = "neon")]
fn store(block: &mut [u8; 8], sums: [int32x4_t; 2]) {
    let drop = vdupq_n_s32(-plain::ACROSS);
    let [low, high] = sums.map(|s| vqmovn_s32(vshlq_s32(s, drop)));
    // SAFETY: the array has the 8 bytes written.
    unsafe { vst1_u8(block.as_mut_ptr(), vqmovun_s16(vcombine_s16(low, high))) };
}

/// The sums of the samples of `four`, each of `N` pairs of taps.
#[inline]
#[target_feature(enable = "neon")]
fn close<const N: usize>(row: &[i16], four: &Four) -> int32x4_t {
    // SAFETY: the array holds the 16 bytes read.
    let places = unsafe { vld1q_u8(four.places.as_ptr()) };
    let (mut low, mut high) = (vdupq_n_s32(0), vdupq_n_s32(0));
    let row = row.get(four.first..).unwrap_or_default();
    let Some(row) = row.get(..8 + 2 * (PAIRS - 1)) else {
        return low;
    };
    for (n, by) in four.weights.iter().enumerate().take(N) {
        let samples = vqtbl1q_u8(vreinterpretq_u8_s16(eight(row, 2 * n)), places);
        let (v, by) = (vreinterpretq_s16_u8(samples), eight(by, 0));
        low = vmlal_s16(low, vget_low_s16(v), vget_low_s16(by));
        high = vmlal_high_s16(high, v, by);
    }
    vpaddq_s32(low, high)
}

/// The sums of the next four samples of `each`.
#[inline]
#[target_feature(enable = "neon")]
fn four<'t>(row: &[i16], each: &mut impl Iterator<Item = (usize, &'t [i16])>) -> int32x4_t {
    let mut one = || {
        let (first, weights) = each.next().unwrap_or_default();
        let mut sum = vdupq_n_s32(0);
        for n in (0..weights.len()).step_by(8) {
            let (v, by) = (eight(row, first + n), eight(weights, n));
            sum = vmlal_s16(sum, vget_low_s16(v), vget_low_s16(by));
            sum = vmlal_high_s16(sum, v, by);
        }
        sum
    };
    let [a, b, c, d] = [one(), one(), one(), one()];
    vpaddq_s32(vpaddq_s32(a, b), vpaddq_s32(c, d))
}
