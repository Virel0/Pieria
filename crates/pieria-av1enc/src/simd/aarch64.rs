//! aarch64: NEON, which every aarch64 processor has; checked for at run time all the same.

mod deblock;
pub(super) use deblock::deblock_eight;

use std::arch::aarch64::{
    int32x4_t, int64x2_t, vabdq_s32, vaddq_s32, vaddq_u32, vaddvq_s64, vaddvq_u32, vdupq_n_s32,
    vdupq_n_s64, vdupq_n_u32, vget_high_s32, vget_low_s32, vld1q_s32, vmaxq_s32, vminq_s32,
    vmlal_s32, vmlaq_n_s32, vreinterpretq_u32_s32, vshlq_s32, vst1q_s32, vsubq_s32,
};

/// Calls `f` after the caller checked NEON; each function below is compiled for it.
macro_rules! neon {
    ($call:expr) => {
        // SAFETY: `super` calls this only when matching a `Level` of NEON, which only
        // `super::level` and `super::levels` make, after `is_aarch64_feature_detected!("neon")`
        // said the processor has it; the function called needs nothing else.
        unsafe { $call }
    };
}

mod rows;
pub(super) use rows::sad_block;

/// Loads four lanes from `s` at `i`; zeros past its end.
#[inline]
#[target_feature(enable = "neon")]
fn load_s32(s: &[i32], i: usize) -> int32x4_t {
    match s.get(i..i + 4) {
        // SAFETY: the slice holds the 4 values read.
        Some(v) => unsafe { vld1q_s32(v.as_ptr()) },
        None => {
            let mut v = [0; 4];
            for (d, &x) in v.iter_mut().zip(s.iter().skip(i)) {
                *d = x;
            }
            // SAFETY: the array holds the 4 values read.
            unsafe { vld1q_s32(v.as_ptr()) }
        }
    }
}

/// Stores the first `count` lanes of `v` into `s` at `i`, as far as `s` goes.
#[inline]
#[target_feature(enable = "neon")]
fn store_s32(s: &mut [i32], i: usize, v: int32x4_t, count: usize) {
    if let (4, Some(whole)) = (count, s.get_mut(i..i + 4)) {
        // SAFETY: the slice holds the 4 values written.
        unsafe { vst1q_s32(whole.as_mut_ptr(), v) };
        return;
    }
    let mut lanes = [0; 4];
    // SAFETY: the array holds the 4 values written.
    unsafe { vst1q_s32(lanes.as_mut_ptr(), v) };
    for (d, &x) in s.iter_mut().skip(i).zip(&lanes).take(count) {
        *d = x;
    }
}

/// `Round2( v, shift )` of each lane: add half, then shift right arithmetically.
#[inline]
#[target_feature(enable = "neon")]
fn round2(v: int32x4_t, shift: u32) -> int32x4_t {
    let half = vdupq_n_s32(1 << (shift - 1));
    vshlq_s32(vaddq_s32(v, half), vdupq_n_s32(-(shift as i32)))
}

/// The taps that are not zero, each with its place, and how many there are: a zero tap adds
/// nothing to a sum, and the filters of inter prediction have at most six that count.
fn live(taps: &[i32; 8]) -> ([(usize, i32); 8], usize) {
    let mut out = [(0, 0); 8];
    let mut count = 0;
    for (t, &tap) in taps.iter().enumerate() {
        if let (true, Some(slot)) = (tap != 0, out.get_mut(count)) {
            *slot = (t, tap);
            count += 1;
        }
    }
    (out, count)
}

/// [`super::filter_rows`] on aarch64.
pub(super) fn filter_rows(
    window: &[i32],
    size: (usize, usize),
    taps: &[i32; 8],
    shift: u32,
    out: &mut [i32],
) {
    neon!(filter_rows_neon(window, size, taps, shift, out));
}

/// [`super::filter_rows`] with NEON: four outputs at a time, each tap's product added in turn.
#[target_feature(enable = "neon")]
fn filter_rows_neon(
    window: &[i32],
    (w, rows): (usize, usize),
    taps: &[i32; 8],
    shift: u32,
    out: &mut [i32],
) {
    let ww = w + 7;
    let (live, count) = live(taps);
    let live = live.get(..count).unwrap_or(&[]);
    for r in 0..rows {
        for c in (0..w).step_by(4) {
            let mut acc = vdupq_n_s32(0);
            for &(t, tap) in live {
                acc = vmlaq_n_s32(acc, load_s32(window, r * ww + c + t), tap);
            }
            store_s32(out, r * w + c, round2(acc, shift), (w - c).min(4));
        }
    }
}

/// [`super::filter_columns`] on aarch64.
pub(super) fn filter_columns(
    input: &[i32],
    size: (usize, usize),
    taps: &[i32; 8],
    clip: (u32, i32),
    out: &mut [i32],
) {
    neon!(filter_columns_neon(input, size, taps, clip, out));
}

/// [`super::filter_columns`] with NEON: four outputs of a row at a time.
#[target_feature(enable = "neon")]
fn filter_columns_neon(
    input: &[i32],
    (w, h): (usize, usize),
    taps: &[i32; 8],
    (shift, max): (u32, i32),
    out: &mut [i32],
) {
    let (zero, top) = (vdupq_n_s32(0), vdupq_n_s32(max));
    let (live, count) = live(taps);
    let live = live.get(..count).unwrap_or(&[]);
    for r in 0..h {
        for c in (0..w).step_by(4) {
            let mut acc = vdupq_n_s32(0);
            for &(t, tap) in live {
                acc = vmlaq_n_s32(acc, load_s32(input, (r + t) * w + c), tap);
            }
            let v = vminq_s32(vmaxq_s32(round2(acc, shift), zero), top);
            store_s32(out, r * w + c, v, (w - c).min(4));
        }
    }
}

/// [`super::sad`] on aarch64.
pub(super) fn sad(a: &[i32], b: &[i32]) -> u64 {
    neon!(sad_neon(a, b))
}

/// [`super::sad`] with NEON: absolute differences of eight samples a step in two registers of
/// four 32-bit lanes, gathered into 64 bits every 4096 steps, before a lane could pass 2^32
/// (4096 differences of at most 2^16).
#[target_feature(enable = "neon")]
fn sad_neon(a: &[i32], b: &[i32]) -> u64 {
    let ((pa, ra), (pb, rb)) = (a.as_chunks::<8>(), b.as_chunks::<8>());
    let mut total = 0u64;
    let mut acc = [vdupq_n_u32(0); 2];
    for (step, (x, y)) in pa.iter().zip(pb).enumerate() {
        for (h, acc) in acc.iter_mut().enumerate() {
            // SAFETY: each array holds 8 values, of which this reads 4 at 4 h < 8.
            let (x, y) = unsafe {
                (
                    vld1q_s32(x.as_ptr().add(4 * h)),
                    vld1q_s32(y.as_ptr().add(4 * h)),
                )
            };
            *acc = vaddq_u32(*acc, vreinterpretq_u32_s32(vabdq_s32(x, y)));
        }
        if step % 4096 == 4095 {
            total += acc.iter().map(|&v| u64::from(vaddvq_u32(v))).sum::<u64>();
            acc = [vdupq_n_u32(0); 2];
        }
    }
    total += acc.iter().map(|&v| u64::from(vaddvq_u32(v))).sum::<u64>();
    total + super::sad_twin(ra, rb)
}

/// [`super::sse`] on aarch64.
pub(super) fn sse(a: &[i32], b: &[i32]) -> u64 {
    neon!(sse_neon(a, b))
}

/// [`super::sse`] with NEON: differences of eight samples a step in 32 bits (samples of 16
/// bits), squared into four 64-bit accumulators of two lanes.
#[target_feature(enable = "neon")]
fn sse_neon(a: &[i32], b: &[i32]) -> u64 {
    let ((pa, ra), (pb, rb)) = (a.as_chunks::<8>(), b.as_chunks::<8>());
    let mut acc: [int64x2_t; 4] = [vdupq_n_s64(0); 4];
    for (x, y) in pa.iter().zip(pb) {
        for h in 0..2 {
            // SAFETY: each array holds 8 values, of which this reads 4 at 4 h < 8.
            let (x, y) = unsafe {
                (
                    vld1q_s32(x.as_ptr().add(4 * h)),
                    vld1q_s32(y.as_ptr().add(4 * h)),
                )
            };
            let d = vsubq_s32(x, y);
            if let Some([lo, hi]) = acc.get_mut(2 * h..2 * h + 2) {
                *lo = vmlal_s32(*lo, vget_low_s32(d), vget_low_s32(d));
                *hi = vmlal_s32(*hi, vget_high_s32(d), vget_high_s32(d));
            }
        }
    }
    let sum: i64 = acc.iter().map(|&v| vaddvq_s64(v)).sum();
    sum as u64 + super::sse_twin(ra, rb)
}

/// The first eight samples of `row` as signed lanes, or its first four with zeros after
/// them where it holds fewer than eight; zeros if it holds fewer than four.
#[inline]
#[target_feature(enable = "neon")]
fn load_row(row: &[u16]) -> std::arch::aarch64::int16x8_t {
    use std::arch::aarch64::{vcombine_u16, vdup_n_u16, vdupq_n_u16, vld1_u16, vld1q_u16};
    let lanes = if let Some(eight) = row.first_chunk::<8>() {
        // SAFETY: the array holds the 8 values read.
        unsafe { vld1q_u16(eight.as_ptr()) }
    } else if let Some(four) = row.first_chunk::<4>() {
        // SAFETY: the array holds the 4 values read.
        vcombine_u16(unsafe { vld1_u16(four.as_ptr()) }, vdup_n_u16(0))
    } else {
        vdupq_n_u16(0)
    };
    std::arch::aarch64::vreinterpretq_s16_u16(lanes)
}

/// [`super::cdef::filter_block`] on aarch64, for blocks of 4 × 4 and 8 × 8 that the window
/// holds.
pub(super) fn cdef_block(
    block: &super::cdef::Block<'_>,
    taps: &[super::cdef::Tap],
    out: &mut [[u16; 8]; 8],
) {
    neon!(cdef_block_neon(block, taps, out));
}

/// [`super::cdef::filter_block`] with NEON: a row of the block in a register, each tap's
/// neighbours in another.
#[target_feature(enable = "neon")]
fn cdef_block_neon(
    block: &super::cdef::Block<'_>,
    taps: &[super::cdef::Tap],
    out: &mut [[u16; 8]; 8],
) {
    use std::arch::aarch64::{
        vabsq_s16, vaddq_s16, vbslq_s16, vcltzq_s16, vdupq_n_s16, vmaxq_s16, vminq_s16,
        vmlaq_n_s16, vnegq_s16, vreinterpretq_u16_s16, vshlq_s16, vshrq_n_s16, vst1q_u16,
        vsubq_s16,
    };
    let zero = vdupq_n_s16(0);
    for (i, line) in out.iter_mut().enumerate().take(block.n) {
        let v = load_row(super::cdef::row(block, i, block.own).unwrap_or(&[]));
        let (mut sum, mut min, mut max) = (zero, v, v);
        for &(after, weight, strength, adjust) in taps {
            let s = load_row(super::cdef::row(block, i, after).unwrap_or(&[]));
            let diff = vsubq_s16(s, v);
            let size = vabsq_s16(diff);
            // A shift left by a negative count shifts right.
            let shifted = vshlq_s16(size, vdupq_n_s16(-(adjust.min(15) as i16)));
            let left = vsubq_s16(vdupq_n_s16(strength), shifted);
            let magnitude = vminq_s16(vmaxq_s16(left, zero), size);
            let signed = vbslq_s16(vcltzq_s16(diff), vnegq_s16(magnitude), magnitude);
            sum = vmlaq_n_s16(sum, signed, weight);
            min = vminq_s16(min, s);
            max = vmaxq_s16(max, s);
        }
        // 8 + sum - (sum < 0): the shift gives -1 in a lane below zero.
        let rounded = vaddq_s16(vaddq_s16(sum, vdupq_n_s16(8)), vshrq_n_s16::<15>(sum));
        let filtered = vaddq_s16(v, vshrq_n_s16::<4>(rounded));
        let held = vminq_s16(vmaxq_s16(filtered, min), max);
        let mut lanes = [0u16; 8];
        // SAFETY: the array holds the 8 values written.
        unsafe { vst1q_u16(lanes.as_mut_ptr(), vreinterpretq_u16_s16(held)) };
        for (d, &lane) in line.iter_mut().zip(&lanes).take(block.n) {
            *d = lane;
        }
    }
}
