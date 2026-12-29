//! The interpolation filters' sums for samples of 8 bits with NEON: sixteen places at once,
//! each tap's products added to sums of 16 bits by a widening multiply-accumulate
//! (`inter/taps.rs` has the arithmetic and its twin, `inter/walk.rs` the way over a block).
//!
//! The multiply is the one of bytes with a sign, as the taps have one: each sample goes
//! down by 128 first, and the sums start higher by 128 times the taps' sum, which in 16
//! bits that wrap comes to the same.

use std::arch::aarch64::{
    int8x8_t, int8x16_t, int16x8_t, uint8x8_t, vaddq_s16, vcombine_u8, vdup_n_s8, vdup_n_u8,
    vdupq_n_s8, vdupq_n_s16, vdupq_n_u8, vdupq_n_u16, veor_u8, veorq_u8, vext_s8, vextq_s8,
    vget_high_s8, vget_low_s8, vld1_u8, vld1q_u8, vmlal_s8, vmull_s8, vqmovn_u16, vqsubq_u16,
    vreinterpret_s8_u8, vreinterpretq_s8_u8, vreinterpretq_u16_s16, vshrq_n_u16, vst1_u8, vst1q_u8,
};

use super::Neon;
use crate::inter::taps::{Block, START, plain, plain_row};
use crate::inter::walk::{Down, Places, Sums, down, walk};

pub(crate) mod wide;

/// The taps of a filter, and what the sums start at. The next field says the processor
/// has NEON, which every function here needs, and the last holds the taps as they came.
#[derive(Clone, Copy)]
struct Taps([int8x8_t; 8], int16x8_t, Neon, [i16; 8]);

/// The samples the sums stand for: `Round2`, less what the sums started above, held to a
/// byte.
#[inline]
#[target_feature(enable = "neon")]
fn finish(sums: int16x8_t) -> uint8x8_t {
    let sums = vreinterpretq_u16_s16(sums);
    vqmovn_u16(vqsubq_u16(vshrq_n_u16::<7>(sums), vdupq_n_u16(128)))
}

/// Sixteen samples, each down by 128.
#[inline]
#[target_feature(enable = "neon")]
fn load(from: &[u8; 16]) -> int8x16_t {
    // SAFETY: the array holds the 16 bytes read.
    let samples = unsafe { vld1q_u8(from.as_ptr()) };
    vreinterpretq_s8_u8(veorq_u8(samples, vdupq_n_u8(0x80)))
}

/// The sums of the products of eight samples of each tap, in two runs so that one tap's needn't
/// wait for the one before.
#[inline]
#[target_feature(enable = "neon")]
fn sums(Taps(taps, start, ..): Taps, [a, b, c, d, e, f, g, h]: [int8x8_t; 8]) -> uint8x8_t {
    let [ta, tb, tc, td, te, tf, tg, th] = taps;
    let even = vmlal_s8(vmlal_s8(start, a, ta), c, tc);
    let even = vmlal_s8(vmlal_s8(even, e, te), g, tg);
    let odd = vmlal_s8(vmull_s8(b, tb), d, td);
    let odd = vmlal_s8(vmlal_s8(odd, f, tf), h, th);
    finish(vaddq_s16(even, odd))
}

/// Sixteen places, from sixteen samples of each tap.
#[inline]
#[target_feature(enable = "neon")]
fn both(taps: Taps, s: [int8x16_t; 8]) -> [u8; 16] {
    let low = sums(taps, s.map(|s| vget_low_s8(s)));
    let high = sums(taps, s.map(|s| vget_high_s8(s)));
    let mut made = [0; 16];
    // SAFETY: the array holds the 16 bytes written.
    unsafe { vst1q_u8(made.as_mut_ptr(), vcombine_u8(low, high)) };
    made
}

/// Eight places, from eight samples of each tap.
#[inline]
#[target_feature(enable = "neon")]
fn one(taps: Taps, s: [int8x8_t; 8]) -> [u8; 8] {
    let mut made = [0; 8];
    // SAFETY: the array holds the 8 bytes written.
    unsafe { vst1_u8(made.as_mut_ptr(), sums(taps, s)) };
    made
}

impl Places for Taps {
    type Sample = u8;

    fn plain_row(self, row: &[u8], step: usize, out: &mut [u8]) {
        plain_row(row, step, &self.3, out);
    }
}

impl Sums for Taps {
    #[inline(always)]
    fn sixteen(self, from: &[u8; 23]) -> [u8; 16] {
        // SAFETY: `self.2` says the processor has NEON.
        unsafe {
            let first = from.first_chunk().map_or(vdupq_n_s8(0), |s| load(s));
            let last = from.last_chunk().map_or(vdupq_n_s8(0), |s| load(s));
            // The seven samples past the first sixteen, from the front.
            let rest = vextq_s8::<9>(last, last);
            both(
                self,
                [
                    first,
                    vextq_s8::<1>(first, rest),
                    vextq_s8::<2>(first, rest),
                    vextq_s8::<3>(first, rest),
                    vextq_s8::<4>(first, rest),
                    vextq_s8::<5>(first, rest),
                    vextq_s8::<6>(first, rest),
                    vextq_s8::<7>(first, rest),
                ],
            )
        }
    }

    #[inline(always)]
    fn eight(self, from: &[u8; 16]) -> [u8; 8] {
        // SAFETY: `self.2` says the processor has NEON.
        unsafe {
            let all = load(from);
            let (low, high) = (vget_low_s8(all), vget_high_s8(all));
            one(
                self,
                [
                    low,
                    vext_s8::<1>(low, high),
                    vext_s8::<2>(low, high),
                    vext_s8::<3>(low, high),
                    vext_s8::<4>(low, high),
                    vext_s8::<5>(low, high),
                    vext_s8::<6>(low, high),
                    vext_s8::<7>(low, high),
                ],
            )
        }
    }

    #[inline(always)]
    fn sixteen_down(self, block: &mut Block<'_, u8>, x: usize) -> bool {
        down::<Self, 16, 16>(self, block, x);
        true
    }
}

impl Down<16> for Taps {
    type Row = int8x16_t;
    type Two = [int8x16_t; 2];

    #[inline(always)]
    fn row(self, from: &[u8; 16]) -> int8x16_t {
        // SAFETY: `self.2` says the processor has NEON.
        unsafe { load(from) }
    }

    #[inline(always)]
    fn two(self, above: int8x16_t, below: int8x16_t) -> [int8x16_t; 2] {
        [above, below]
    }

    #[inline(always)]
    fn made(self, [[a, b], [c, d], [e, f], [g, h]]: [[int8x16_t; 2]; 4]) -> [u8; 16] {
        // SAFETY: `self.2` says the processor has NEON.
        unsafe { both(self, [a, b, c, d, e, f, g, h]) }
    }
}

impl Down<8> for Taps {
    type Row = int8x8_t;
    type Two = [int8x8_t; 2];

    #[inline(always)]
    fn row(self, from: &[u8; 8]) -> int8x8_t {
        // SAFETY: `self.2` says the processor has NEON, and the array holds the 8 bytes read.
        unsafe { vreinterpret_s8_u8(veor_u8(vld1_u8(from.as_ptr()), vdup_n_u8(0x80))) }
    }

    #[inline(always)]
    fn two(self, above: int8x8_t, below: int8x8_t) -> [int8x8_t; 2] {
        [above, below]
    }

    #[inline(always)]
    fn made(self, [[a, b], [c, d], [e, f], [g, h]]: [[int8x8_t; 2]; 4]) -> [u8; 8] {
        // SAFETY: `self.2` says the processor has NEON.
        unsafe { one(self, [a, b, c, d, e, f, g, h]) }
    }
}

/// [`crate::simd::eight_tap`] with NEON.
#[target_feature(enable = "neon")]
pub(crate) fn run(block: Block<'_, u8>, has: Neon) {
    // A whole sample's filter has a tap of 128, which is no byte with a sign.
    if block.taps.iter().any(|tap| !(-128..128).contains(tap)) {
        return plain(block);
    }
    let sum: i16 = block.taps.iter().sum();
    let start = vdupq_n_s16((START as i16).wrapping_add(sum.wrapping_mul(128)));
    let taps = block.taps.map(|tap| vdup_n_s8(tap as i8));
    walk(Taps(taps, start, has, *block.taps), block);
}
