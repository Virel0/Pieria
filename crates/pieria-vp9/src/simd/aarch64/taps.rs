//! The interpolation filters' sums for samples of 8 bits with NEON: sixteen places at once,
//! each tap's products added to sums of 16 bits by a widening multiply-accumulate
//! (`inter/taps.rs` has the arithmetic and its twin, `inter/walk.rs` the way over a block).
//!
//! The multiply is the one of bytes with a sign, as the taps have one: each sample goes
//! down by 128 first, and the sums start higher by 128 times the taps' sum, which in 16
//! bits that wrap comes to the same.

use std::arch::aarch64::{
    int8x8_t, int16x8_t, uint8x8_t, vaddq_s16, vcombine_u8, vdup_n_s8, vdup_n_u8, vdupq_n_s16,
    vdupq_n_u8, vdupq_n_u16, veor_u8, veorq_u8, vget_high_s8, vget_low_s8, vld1_u8, vld1q_u8,
    vmlal_s8, vqmovn_u16, vqsubq_u16, vreinterpret_s8_u8, vreinterpretq_s8_u8,
    vreinterpretq_u16_s16, vshrq_n_u16, vst1_u8, vst1q_u8,
};

use super::Neon;
use crate::inter::taps::{Block, START, plain};
use crate::inter::walk::{Sums, walk};

/// The taps of a filter, and what the sums start at. The last field says the processor
/// has NEON, which every function here needs.
#[derive(Clone, Copy)]
struct Taps([int8x8_t; 8], int16x8_t, Neon);

/// The samples the sums stand for: `Round2`, less what the sums started above, held to a
/// byte.
#[inline]
#[target_feature(enable = "neon")]
fn finish(sums: int16x8_t) -> uint8x8_t {
    let sums = vreinterpretq_u16_s16(sums);
    vqmovn_u16(vqsubq_u16(vshrq_n_u16::<7>(sums), vdupq_n_u16(128)))
}

#[inline]
#[target_feature(enable = "neon")]
fn sixteen(Taps(taps, start, _): Taps, from: [&[u8; 16]; 8]) -> [u8; 16] {
    let down = vdupq_n_u8(0x80);
    let samples = from.map(|from| {
        // SAFETY: the array holds the 16 bytes read.
        vreinterpretq_s8_u8(veorq_u8(unsafe { vld1q_u8(from.as_ptr()) }, down))
    });
    // Two runs of sums for each half, so that one tap's needn't wait for the one before.
    let (mut low, mut high) = ([start, vdupq_n_s16(0)], [start, vdupq_n_s16(0)]);
    for (pair, taps) in samples
        .as_chunks::<2>()
        .0
        .iter()
        .zip(taps.as_chunks::<2>().0)
    {
        for ((low, high), (&samples, &tap)) in
            low.iter_mut().zip(&mut high).zip(pair.iter().zip(taps))
        {
            *low = vmlal_s8(*low, vget_low_s8(samples), tap);
            *high = vmlal_s8(*high, vget_high_s8(samples), tap);
        }
    }
    let [low, high] = [low, high].map(|[even, odd]| finish(vaddq_s16(even, odd)));
    let mut made = [0; 16];
    // SAFETY: the array holds the 16 bytes written.
    unsafe { vst1q_u8(made.as_mut_ptr(), vcombine_u8(low, high)) };
    made
}

#[inline]
#[target_feature(enable = "neon")]
fn eight(Taps(taps, start, _): Taps, from: [&[u8; 8]; 8]) -> [u8; 8] {
    let down = vdup_n_u8(0x80);
    let samples = from.map(|from| {
        // SAFETY: the array holds the 8 bytes read.
        vreinterpret_s8_u8(veor_u8(unsafe { vld1_u8(from.as_ptr()) }, down))
    });
    let mut sums = [start, vdupq_n_s16(0)];
    for (pair, taps) in samples
        .as_chunks::<2>()
        .0
        .iter()
        .zip(taps.as_chunks::<2>().0)
    {
        for (sums, (&samples, &tap)) in sums.iter_mut().zip(pair.iter().zip(taps)) {
            *sums = vmlal_s8(*sums, samples, tap);
        }
    }
    let [even, odd] = sums;
    let mut made = [0; 8];
    // SAFETY: the array holds the 8 bytes written.
    unsafe { vst1_u8(made.as_mut_ptr(), finish(vaddq_s16(even, odd))) };
    made
}

impl Sums for Taps {
    #[inline(always)]
    fn sixteen(self, from: [&[u8; 16]; 8]) -> [u8; 16] {
        // SAFETY: `self.2` says the processor has NEON.
        unsafe { sixteen(self, from) }
    }

    #[inline(always)]
    fn eight(self, from: [&[u8; 8]; 8]) -> [u8; 8] {
        // SAFETY: `self.2` says the processor has NEON.
        unsafe { eight(self, from) }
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
    walk(Taps(taps, start, has), block);
}
