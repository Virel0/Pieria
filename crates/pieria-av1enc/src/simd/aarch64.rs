//! aarch64: NEON, which every aarch64 processor has; checked for at run time all the same.

mod deblock;
pub(super) use deblock::deblock_eight;

/// Calls `f` after the caller checked NEON; each function below is compiled for it.
macro_rules! neon {
    ($call:expr) => {
        // SAFETY: `super` calls this only when matching a `Level` of NEON, which only
        // `super::level` and `super::levels` make, after `is_aarch64_feature_detected!("neon")`
        // said the processor has it; the function called needs nothing else.
        unsafe { $call }
    };
}

mod bytes;
pub(super) use bytes::sad_bytes;
mod rows;
pub(super) use rows::sad_block;
mod taps;
pub(super) use taps::down as taps_down;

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
    neon!(cdef_block_neon::<false>(block, taps, out));
}

/// [`super::cdef::filter_block_edged`] on aarch64, for blocks of 4 × 4 and 8 × 8 that the
/// window holds.
pub(super) fn cdef_block_edged(
    block: &super::cdef::Block<'_>,
    taps: &[super::cdef::Tap],
    out: &mut [[u16; 8]; 8],
) {
    neon!(cdef_block_neon::<true>(block, taps, out));
}

/// [`super::cdef::filter_block`] with NEON, or [`super::cdef::filter_block_edged`] if
/// `EDGED`: a row of the block in a register, each tap's neighbours in another.
#[target_feature(enable = "neon")]
fn cdef_block_neon<const EDGED: bool>(
    block: &super::cdef::Block<'_>,
    taps: &[super::cdef::Tap],
    out: &mut [[u16; 8]; 8],
) {
    use std::arch::aarch64::{
        vabsq_s16, vaddq_s16, vbslq_s16, vceqq_s16, vcltzq_s16, vdupq_n_s16, vmaxq_s16, vminq_s16,
        vmlaq_n_s16, vnegq_s16, vreinterpretq_u16_s16, vshlq_s16, vshrq_n_s16, vst1q_u16,
        vsubq_s16,
    };
    let zero = vdupq_n_s16(0);
    for (i, line) in out.iter_mut().enumerate().take(block.n) {
        let v = load_row(super::cdef::row(block, i, block.own).unwrap_or(&[]));
        let (mut sum, mut min, mut max) = (zero, v, v);
        for &(after, weight, strength, adjust) in taps {
            let s = load_row(super::cdef::row(block, i, after).unwrap_or(&[]));
            // A neighbour outside the frame, all ones, counts as the sample itself.
            let s = match EDGED {
                true => vbslq_s16(vceqq_s16(s, vdupq_n_s16(-1)), v, s),
                false => s,
            };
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
