//! The CDEF filter with NEON: a row of the block in a register and each tap's neighbours in
//! another, the rows found through one check a tap ([`Held`]) and each tap's strength,
//! shift and weight made into registers once a block.

use std::arch::aarch64::{
    int16x8_t, vabsq_s16, vaddq_s16, vbslq_s16, vceqq_s16, vcltzq_s16, vcombine_u16, vdup_n_u16,
    vdupq_n_s16, vld1_u16, vld1q_u16, vmaxq_s16, vminq_s16, vmlaq_s16, vnegq_s16,
    vreinterpretq_s16_u16, vreinterpretq_u16_s16, vshlq_s16, vshrq_n_s16, vst1q_u16, vsubq_s16,
};

use crate::simd::cdef::{Block, Tap, filter_block_edged_twin, filter_block_twin};
use crate::simd::held::Held;

/// A tap's rows, and its strength, shift and weight in every lane.
type Made<'a, const N: usize> = (Held<'a, N, u16>, int16x8_t, int16x8_t, int16x8_t);

/// A row of 8 samples as signed lanes, or of 4 with zeros after them.
#[inline]
#[target_feature(enable = "neon")]
fn lanes<const N: usize>(row: &[u16; N]) -> int16x8_t {
    let lanes = if let Some(eight) = row.first_chunk::<8>() {
        // SAFETY: the array holds the 8 values read.
        unsafe { vld1q_u16(eight.as_ptr()) }
    } else if let Some(four) = row.first_chunk::<4>() {
        // SAFETY: the array holds the 4 values read.
        vcombine_u16(unsafe { vld1_u16(four.as_ptr()) }, vdup_n_u16(0))
    } else {
        vcombine_u16(vdup_n_u16(0), vdup_n_u16(0))
    };
    vreinterpretq_s16_u16(lanes)
}

/// [`crate::simd::cdef::filter_block`] with NEON, or
/// [`crate::simd::cdef::filter_block_edged`] if `EDGED`, for blocks of 8 × 8 and 4 × 4.
#[target_feature(enable = "neon")]
pub(super) fn block<const EDGED: bool>(block: &Block<'_>, taps: &[Tap], out: &mut [[u16; 8]; 8]) {
    let done = match block.n {
        8 => sized::<8, EDGED>(block, taps, out),
        4 => sized::<4, EDGED>(block, taps, out),
        _ => None,
    };
    if done.is_none() {
        match EDGED {
            true => filter_block_edged_twin(block, taps, out),
            false => filter_block_twin(block, taps, out),
        }
    }
}

/// [`block`] for a block `N` wide and up to 12 taps; none, with nothing written, if the
/// window doesn't hold a row of them.
#[inline]
#[target_feature(enable = "neon")]
fn sized<const N: usize, const EDGED: bool>(
    block: &Block<'_>,
    taps: &[Tap],
    out: &mut [[u16; 8]; 8],
) -> Option<()> {
    let rows = |after: usize| Held::<N, u16>::new(block.window.get(after..)?, block.stride, N);
    let own = rows(block.own)?;
    let zero = vdupq_n_s16(0);
    let mut made: [Made<'_, N>; 12] = [(own, zero, zero, zero); 12];
    if taps.len() > made.len() {
        return None;
    }
    for (slot, &(after, weight, strength, adjust)) in made.iter_mut().zip(taps) {
        // A shift left by a negative count shifts right.
        let shift = vdupq_n_s16(-(adjust.min(15) as i16));
        *slot = (
            rows(after)?,
            vdupq_n_s16(strength),
            shift,
            vdupq_n_s16(weight),
        );
    }
    let gone = vdupq_n_s16(-1);
    for (i, line) in out.iter_mut().enumerate().take(N) {
        let v = lanes(own.row(i));
        let (mut sum, mut min, mut max) = (zero, v, v);
        for (held, strength, shift, weight) in made.iter().take(taps.len()) {
            let s = lanes(held.row(i));
            // A neighbour outside the frame, all ones, counts as the sample itself.
            let s = match EDGED {
                true => vbslq_s16(vceqq_s16(s, gone), v, s),
                false => s,
            };
            let diff = vsubq_s16(s, v);
            let size = vabsq_s16(diff);
            let left = vsubq_s16(*strength, vshlq_s16(size, *shift));
            let magnitude = vminq_s16(vmaxq_s16(left, zero), size);
            let signed = vbslq_s16(vcltzq_s16(diff), vnegq_s16(magnitude), magnitude);
            sum = vmlaq_s16(sum, signed, *weight);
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
        for (d, &lane) in line.iter_mut().zip(&lanes).take(N) {
            *d = lane;
        }
    }
    Some(())
}
