//! The CDEF filter of bytes with NEON: two rows of the block in a register of sixteen
//! bytes and each tap's neighbours in another, the rows found through one check a tap
//! ([`Held`]); a neighbour's share stays a byte, and those of one weight add up in bytes
//! with a sign, widened once for the two rows, times the weight.

use std::arch::aarch64::{
    int8x16_t, int16x8_t, uint8x16_t, vabdq_u8, vaddq_s8, vaddq_s16, vcltq_u8, vcombine_u8,
    vdupq_n_s8, vdupq_n_s16, vdupq_n_u8, veorq_u8, vget_high_s8, vget_high_u8, vget_low_s8,
    vget_low_u8, vld1_u8, vmaxq_u8, vminq_u8, vmlal_s8, vmovl_u8, vqmovun_s16, vqsubq_u8,
    vreinterpretq_s8_u8, vreinterpretq_s16_u16, vshlq_u8, vshrq_n_s16, vst1q_u8, vsubq_s8,
};

use crate::simd::cdef::Tap;
use crate::simd::cdef::bytes::{Block, N, filter_block_twin};
use crate::simd::held::Held;

/// A tap's rows, its strength and its shift in every lane, and its weight less one.
type Made<'a> = (Held<'a, N, u8>, uint8x16_t, int8x16_t, usize);

/// Rows `i` and `i + 1` of `held` side by side.
#[inline]
#[target_feature(enable = "neon")]
fn pair(held: &Held<'_, N, u8>, i: usize) -> uint8x16_t {
    // SAFETY: each array holds the 8 bytes read.
    unsafe {
        vcombine_u8(
            vld1_u8(held.row(i).as_ptr()),
            vld1_u8(held.row(i + 1).as_ptr()),
        )
    }
}

/// [`crate::simd::cdef::bytes::filter_block`] with NEON, for taps the vector code takes
/// ([`crate::simd::cdef::bytes::narrow`]) and a window that holds their rows.
#[target_feature(enable = "neon")]
pub(super) fn block(block: &Block<'_>, taps: &[Tap], out: &mut [[u8; N]; N]) {
    if sized(block, taps, out).is_none() {
        filter_block_twin(block, taps, out);
    }
}

/// The halves of sixteen sums of 16 bits rounded as the filter rounds a sample's sum and
/// added to the samples `v`, held at 0 to 255.
#[inline]
#[target_feature(enable = "neon")]
fn filtered(v: uint8x16_t, [low, high]: [int16x8_t; 2]) -> uint8x16_t {
    let of = |sum: int16x8_t, v: int16x8_t| {
        // 8 + sum - (sum < 0): the shift gives -1 in a lane below zero.
        let rounded = vaddq_s16(vaddq_s16(sum, vdupq_n_s16(8)), vshrq_n_s16::<15>(sum));
        vqmovun_s16(vaddq_s16(v, vshrq_n_s16::<4>(rounded)))
    };
    let wide = |half| vreinterpretq_s16_u16(vmovl_u8(half));
    vcombine_u8(
        of(low, wide(vget_low_u8(v))),
        of(high, wide(vget_high_u8(v))),
    )
}

/// [`block`]; none, with nothing written, if the window doesn't hold a row of the taps
/// or there are more than twelve.
#[inline]
#[target_feature(enable = "neon")]
fn sized(block: &Block<'_>, taps: &[Tap], out: &mut [[u8; N]; N]) -> Option<()> {
    let rows = |after: usize| Held::<N, u8>::new(block.window.get(after..)?, block.stride, N);
    let own = rows(block.own)?;
    let zero = vdupq_n_s8(0);
    let mut made: [Made<'_>; 12] = [(own, vdupq_n_u8(0), zero, 0); 12];
    if taps.len() > made.len() {
        return None;
    }
    for (slot, &(after, weight, strength, adjust)) in made.iter_mut().zip(taps) {
        // A shift left by a negative count shifts right; past 7 it leaves nothing.
        let shift = vdupq_n_s8(-(adjust.min(8) as i8));
        let weight = usize::try_from(weight - 1).ok().filter(|&w| w < 4)?;
        *slot = (rows(after)?, vdupq_n_u8(strength as u8), shift, weight);
    }
    for (i, lines) in out.as_chunks_mut::<2>().0.iter_mut().enumerate() {
        let v = pair(&own, 2 * i);
        let (mut min, mut max) = (v, v);
        // The shares of the taps of each weight, 1 to 4, each in a register of its own.
        let (mut one, mut two, mut three, mut four) = (zero, zero, zero, zero);
        for (held, strength, shift, weight) in made.iter().take(taps.len()) {
            let s = pair(held, 2 * i);
            let size = vabdq_u8(s, v);
            let magnitude = vminq_u8(vqsubq_u8(*strength, vshlq_u8(size, *shift)), size);
            // All ones where the neighbour is the smaller: the share's sign.
            let below = vcltq_u8(s, v);
            let signed = vsubq_s8(
                vreinterpretq_s8_u8(veorq_u8(magnitude, below)),
                vreinterpretq_s8_u8(below),
            );
            match *weight {
                0 => one = vaddq_s8(one, signed),
                1 => two = vaddq_s8(two, signed),
                2 => three = vaddq_s8(three, signed),
                _ => four = vaddq_s8(four, signed),
            }
            min = vminq_u8(min, s);
            max = vmaxq_u8(max, s);
        }
        let mut wide = [vdupq_n_s16(0); 2];
        for (weight, sum) in (1i8..).zip([one, two, three, four]) {
            let [low, high] = &mut wide;
            *low = vmlal_s8(
                *low,
                vget_low_s8(sum),
                std::arch::aarch64::vdup_n_s8(weight),
            );
            *high = vmlal_s8(
                *high,
                vget_high_s8(sum),
                std::arch::aarch64::vdup_n_s8(weight),
            );
        }
        let made = vminq_u8(vmaxq_u8(filtered(v, wide), min), max);
        let mut both = [0u8; 16];
        // SAFETY: the array holds the 16 bytes written.
        unsafe { vst1q_u8(both.as_mut_ptr(), made) };
        let (first, second) = both.split_at(N);
        let [a, b] = lines;
        a.copy_from_slice(first);
        b.copy_from_slice(second);
    }
    Some(())
}
