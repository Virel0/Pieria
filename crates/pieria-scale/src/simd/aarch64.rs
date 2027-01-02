//! aarch64: NEON, checked for at run time.

use std::arch::aarch64::{
    float32x4_t, int16x8_t, int32x4_t, uint16x4_t, vaddq_f32, vaddq_s32, vcombine_s16, vdivq_f32,
    vdupq_n_f32, vdupq_n_s16, vdupq_n_s32, vdupq_n_u16, vget_low_s16, vld1_u8, vld1q_f32,
    vld1q_s16, vld1q_u8, vmaxq_f32, vminq_f32, vminq_s32, vminq_u16, vmlal_high_n_s16,
    vmlal_high_s16, vmlal_n_s16, vmlal_s16, vmovl_u8, vmulq_f32, vmulq_n_f32, vnegq_f32,
    vpaddq_s32, vqmovn_s32, vqmovun_s16, vqmovun_s32, vqshrn_high_n_s32, vqshrn_n_s32,
    vqshrun_high_n_s32, vqshrun_n_s32, vqtbl1q_u8, vreinterpretq_s16_u8, vreinterpretq_s16_u16,
    vreinterpretq_s32_f32, vreinterpretq_u8_s16, vreinterpretq_u16_u8, vshlq_s32, vshlq_u16,
    vshrq_n_s32, vst1_u8, vst1_u16, vst1q_s16, vst1q_u16, vsubq_f32, vsubq_s32,
};

use crate::plain::{self, LEAST, Mix};
use crate::taps::{Four, MOST, PAD, PAIRS, REACH, Taps};
use crate::tone::{Lanes, Light, PLACE, Sdr, TOP};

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
pub(super) fn down(rows: &[&[u8]], weights: &[i16], depth: u8, out: &mut [i16]) {
    match depth {
        8 => checked!(down_with::<8, 8>(rows, weights, out)),
        10 => checked!(down_with::<10, 16>(rows, weights, out)),
        12 => checked!(down_with::<12, 16>(rows, weights, out)),
        _ => plain::down(0, rows, weights, depth, out),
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

/// [`plain::places`].
pub(super) fn places(samples: &[Lanes<i16>; 3], by: &Mix, out: &mut Lanes<u16>) {
    checked!(places_with(samples, by, out));
}

/// [`plain::sdr`].
pub(super) fn sdr(
    rgb: &[Lanes<f32>; 3],
    grey: (&Lanes<f32>, &[Lanes<f32>; 2]),
    light: &Light,
    out: &mut [Lanes<u16>; 3],
) {
    checked!(sdr_with(rgb, grey, light, out));
}

/// The eight samples of `DEPTH` bits in block `n` of `row`, in 16 bits each: zeros where it doesn't
/// hold them.
#[inline]
#[target_feature(enable = "neon")]
fn samples<const DEPTH: u8, const BYTES: usize>(row: &[[u8; BYTES]], n: usize) -> int16x8_t {
    let Some(block) = row.get(n) else {
        return vdupq_n_s16(0);
    };
    if let Some(s) = block.first_chunk::<16>() {
        // SAFETY: the array holds the 16 bytes read.
        let s = vreinterpretq_u16_u8(unsafe { vld1q_u8(s.as_ptr()) });
        return vreinterpretq_s16_u16(vshlq_u16(s, vdupq_n_s16(i16::from(DEPTH) - 16)));
    }
    match block.first_chunk::<8>() {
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
fn down_with<const DEPTH: u8, const BYTES: usize>(
    rows: &[&[u8]],
    weights: &[i16],
    out: &mut [i16],
) {
    // The usual numbers of rows each in a loop of its own.
    match rows.len() {
        2 => down_of::<DEPTH, BYTES, 2>(rows, weights, out),
        4 => down_of::<DEPTH, BYTES, 4>(rows, weights, out),
        6 => down_of::<DEPTH, BYTES, 6>(rows, weights, out),
        8 => down_of::<DEPTH, BYTES, 8>(rows, weights, out),
        _ => down_of::<DEPTH, BYTES, MOST>(rows, weights, out),
    }
}

/// [`plain::down`] of `N` rows, or at most as many for [`MOST`].
#[target_feature(enable = "neon")]
fn down_of<const DEPTH: u8, const BYTES: usize, const N: usize>(
    rows: &[&[u8]],
    weights: &[i16],
    out: &mut [i16],
) {
    let shift = i32::from(DEPTH);
    let (half, drop) = (vdupq_n_s32(1 << (shift - 1)), vdupq_n_s32(-shift));
    let (blocks, rest) = out.as_chunks_mut::<8>();
    let count = blocks.len();
    let done = 8 * count;
    // Each row cut to the blocks put out, so that one count is enough for all in the loop.
    let taps: [(&[[u8; BYTES]], i16); N] = std::array::from_fn(|at| {
        let row = rows.get(at).map_or(&[][..], |row| row.as_chunks().0);
        let by = weights.get(at).copied().unwrap_or(0);
        (row.get(..count).unwrap_or_default(), by)
    });
    let taps = match N {
        MOST => taps.get(..rows.len()).unwrap_or(&taps),
        _ => &taps,
    };
    if taps.iter().any(|(row, _)| row.len() != count) {
        return plain::down(0, rows, weights, DEPTH, out);
    }
    for (n, block) in (0..count).zip(blocks) {
        let (mut low, mut high) = (half, half);
        for (row, by) in taps {
            let row = samples::<DEPTH, BYTES>(row, n);
            low = vmlal_n_s16(low, vget_low_s16(row), *by);
            high = vmlal_high_n_s16(high, row, *by);
        }
        let [low, high] = [low, high].map(|s| vqmovn_s32(vshlq_s32(s, drop)));
        // SAFETY: the array has the 16 bytes written.
        unsafe { vst1q_s16(block.as_mut_ptr(), vcombine_s16(low, high)) };
    }
    if !rest.is_empty() {
        plain::down(done, rows, weights, DEPTH, out);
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
        match taps.each() {
            2 => across_fours::<1, T>(row, taps.fours(), bias, blocks, put),
            4 => across_fours::<2, T>(row, taps.fours(), bias, blocks, put),
            6 => across_fours::<3, T>(row, taps.fours(), bias, blocks, put),
            _ => across_fours::<PAIRS, T>(row, taps.fours(), bias, blocks, put),
        }
    } else {
        let mut each = taps.padded();
        for block in blocks {
            let low = vaddq_s32(four(row, &mut each), bias_4);
            put(block, [low, vaddq_s32(four(row, &mut each), bias_4)]);
        }
    }
}

/// [`across_with`] for samples of `N` pairs of taps each, which lie in `fours`.
#[inline]
#[target_feature(enable = "neon")]
fn across_fours<const N: usize, T>(
    row: &[i16],
    fours: &[Four],
    bias: i32,
    blocks: &mut [[T; 8]],
    put: impl Fn(&mut [T; 8], [int32x4_t; 2]),
) {
    let bias = vdupq_n_s32(bias);
    let (pairs, _) = fours.as_chunks::<2>();
    for (block, fours) in blocks.iter_mut().zip(pairs) {
        let sums = fours.each_ref().map(|four| close::<N>(row, four));
        put(block, sums.map(|s| vaddq_s32(s, bias)));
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
    let first = four.first as usize;
    let row = row.get(first..first + REACH);
    let Some(row) = row.and_then(<[i16]>::first_chunk::<REACH>) else {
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

/// Eight values.
#[inline]
#[target_feature(enable = "neon")]
fn load(values: &[i16; 8]) -> int16x8_t {
    // SAFETY: the array holds the 16 bytes read.
    unsafe { vld1q_s16(values.as_ptr()) }
}

/// The sums of the next four samples of `each`.
#[inline]
#[target_feature(enable = "neon")]
fn four<'t>(row: &[i16], each: &mut impl Iterator<Item = (usize, &'t [i16])>) -> int32x4_t {
    let mut one = || {
        let (first, weights) = each.next().unwrap_or_default();
        let mut sum = vdupq_n_s32(0);
        // Cut to the taps once, neither has to be looked at again for each eight.
        let row = row.get(first..first + weights.len()).unwrap_or_default();
        for (v, by) in row.as_chunks().0.iter().zip(weights.as_chunks().0) {
            let (v, by) = (load(v), load(by));
            sum = vmlal_s16(sum, vget_low_s16(v), vget_low_s16(by));
            sum = vmlal_high_s16(sum, v, by);
        }
        sum
    };
    let [a, b, c, d] = [one(), one(), one(), one()];
    vpaddq_s32(vpaddq_s32(a, b), vpaddq_s32(c, d))
}

#[target_feature(enable = "neon")]
fn places_with(samples: &[Lanes<i16>; 3], by: &Mix, out: &mut Lanes<u16>) {
    let (bias, top) = (vdupq_n_s32(by.bias), vdupq_n_u16(TOP as u16));
    let (blocks, _) = out.as_chunks_mut::<8>();
    for (n, block) in blocks.iter_mut().enumerate() {
        let (mut low, mut high) = (bias, bias);
        for (row, by) in samples.iter().zip(by.by) {
            let row = eight(row, 8 * n);
            low = vmlal_n_s16(low, vget_low_s16(row), by);
            high = vmlal_high_n_s16(high, row, by);
        }
        let places = vqshrun_high_n_s32::<PLACE>(vqshrun_n_s32::<PLACE>(low), high);
        // SAFETY: the array has the 16 bytes written.
        unsafe { vst1q_u16(block.as_mut_ptr(), vminq_u16(places, top)) };
    }
}

/// Four values of `row`, the `n`th four.
#[inline]
#[target_feature(enable = "neon")]
fn floats(row: &Lanes<f32>, n: usize) -> float32x4_t {
    match row.as_chunks::<4>().0.get(n) {
        // SAFETY: the array holds the 16 bytes read.
        Some(four) => unsafe { vld1q_f32(four.as_ptr()) },
        None => vdupq_n_f32(0.0),
    }
}

/// The places of `values`, by `DROP`, the bits dropped, and the first place and the last.
#[inline]
#[target_feature(enable = "neon")]
fn placed<const DROP: i32>(values: float32x4_t, [first, last]: [i32; 2]) -> uint16x4_t {
    let places = vshrq_n_s32::<DROP>(vreinterpretq_s32_f32(values));
    let places = vsubq_s32(places, vdupq_n_s32(first));
    vqmovun_s32(vminq_s32(places, vdupq_n_s32(last)))
}

#[target_feature(enable = "neon")]
fn sdr_with(
    rgb: &[Lanes<f32>; 3],
    (luminance, lines): (&Lanes<f32>, &[Lanes<f32>; 2]),
    light: &Light,
    out: &mut [Lanes<u16>; 3],
) {
    let (one, least) = (vdupq_n_f32(1.0), vdupq_n_f32(LEAST));
    let [to_r, to_g, to_b] = out.each_mut().map(|c| c.as_chunks_mut::<4>().0);
    for (n, ((to_r, to_g), to_b)) in to_r.iter_mut().zip(to_g).zip(to_b).enumerate() {
        let [r, g, b] = rgb.each_ref().map(|c| floats(c, n));
        let [start, rise] = lines.each_ref().map(|c| floats(c, n));
        let grey = floats(luminance, n);
        let factor = vaddq_f32(start, vmulq_f32(rise, grey));
        let y = vminq_f32(vmulq_f32(grey, factor), one);
        let (red, blue) = (vsubq_f32(r, g), vsubq_f32(b, g));
        let [mut r, mut g, mut b] = [y; 3];
        for (c, [by_red, by_blue]) in [&mut r, &mut g, &mut b].into_iter().zip(light.apart) {
            let apart = vaddq_f32(vmulq_n_f32(red, by_red), vmulq_n_f32(blue, by_blue));
            *c = vmulq_f32(apart, factor);
        }
        let above = vmaxq_f32(vmaxq_f32(r, g), b);
        let below = vnegq_f32(vminq_f32(vminq_f32(r, g), b));
        let room = vsubq_f32(one, y);
        let keep = vminq_f32(
            vdivq_f32(room, vmaxq_f32(vmaxq_f32(above, room), least)),
            vdivq_f32(y, vmaxq_f32(vmaxq_f32(below, y), least)),
        );
        for (to, c) in [to_r, to_g, to_b].into_iter().zip([r, g, b]) {
            let light = vaddq_f32(y, vmulq_f32(keep, c));
            let at = placed::<{ Sdr::DROP }>(light, [Sdr::FIRST, Sdr::LAST]);
            // SAFETY: the array has the 8 bytes written.
            unsafe { vst1_u16(to.as_mut_ptr(), at) };
        }
    }
}
