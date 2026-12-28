//! The interpolation filters' sums for samples above 8 bits with NEON: eight places at once,
//! each tap's products added to sums of 32 bits by a widening multiply-accumulate
//! (`inter/taps.rs` has the arithmetic and its twin, `inter/walk.rs` the way over a block).

use std::arch::aarch64::{
    int16x4_t, int16x8_t, uint16x4_t, uint16x8_t, vaddq_s32, vcombine_u16, vdupq_n_u16, vextq_s16,
    vget_low_s16, vld1q_s16, vld1q_u16, vminq_u16, vmlal_high_laneq_s16, vmlal_laneq_s16,
    vmull_high_laneq_s16, vmull_laneq_s16, vqrshrun_n_s32, vreinterpretq_s16_u16, vst1q_u16,
};

use super::super::Neon;
use crate::inter::taps::{Block, wide_row};
use crate::inter::walk::{Down, Places, Sums, walk};

/// The taps of a filter, and the largest sample.
#[derive(Clone, Copy)]
struct Taps<'a> {
    all: int16x8_t,
    max: uint16x8_t,
    /// The taps as they came.
    taps: &'a [i16; 8],
    most: i32,
    /// Says the processor has NEON, which every function here needs.
    _has: Neon,
}

#[inline]
#[target_feature(enable = "neon")]
fn load(from: &[u16; 8]) -> int16x8_t {
    // SAFETY: the array holds the 16 bytes read.
    vreinterpretq_s16_u16(unsafe { vld1q_u16(from.as_ptr()) })
}

/// The samples of the first four places, from the samples of each tap: the products in two runs, so
/// that one tap's needn't wait for the one before, then `Round2` held above 0.
#[inline]
#[target_feature(enable = "neon")]
fn low(t: int16x8_t, [a, b, c, d, e, f, g, h]: [int16x4_t; 8]) -> uint16x4_t {
    let even = vmlal_laneq_s16::<2>(vmull_laneq_s16::<0>(a, t), c, t);
    let even = vmlal_laneq_s16::<6>(vmlal_laneq_s16::<4>(even, e, t), g, t);
    let odd = vmlal_laneq_s16::<3>(vmull_laneq_s16::<1>(b, t), d, t);
    let odd = vmlal_laneq_s16::<7>(vmlal_laneq_s16::<5>(odd, f, t), h, t);
    vqrshrun_n_s32::<7>(vaddq_s32(even, odd))
}

/// [`low`] for the last four places.
#[inline]
#[target_feature(enable = "neon")]
fn high(t: int16x8_t, [a, b, c, d, e, f, g, h]: [int16x8_t; 8]) -> uint16x4_t {
    let even = vmlal_high_laneq_s16::<2>(vmull_high_laneq_s16::<0>(a, t), c, t);
    let even = vmlal_high_laneq_s16::<6>(vmlal_high_laneq_s16::<4>(even, e, t), g, t);
    let odd = vmlal_high_laneq_s16::<3>(vmull_high_laneq_s16::<1>(b, t), d, t);
    let odd = vmlal_high_laneq_s16::<7>(vmlal_high_laneq_s16::<5>(odd, f, t), h, t);
    vqrshrun_n_s32::<7>(vaddq_s32(even, odd))
}

/// Eight places, from eight samples of each tap.
#[inline]
#[target_feature(enable = "neon")]
fn eight(taps: Taps<'_>, s: [int16x8_t; 8]) -> [u16; 8] {
    let first = low(taps.all, s.map(|s| vget_low_s16(s)));
    let both = vminq_u16(vcombine_u16(first, high(taps.all, s)), taps.max);
    let mut made = [0; 8];
    // SAFETY: the array holds the 16 bytes written.
    unsafe { vst1q_u16(made.as_mut_ptr(), both) };
    made
}

/// Eight places across, from the eight samples from the first on and the eight after them.
#[inline]
#[target_feature(enable = "neon")]
fn across(taps: Taps<'_>, s: int16x8_t, next: int16x8_t) -> [u16; 8] {
    eight(
        taps,
        [
            s,
            vextq_s16::<1>(s, next),
            vextq_s16::<2>(s, next),
            vextq_s16::<3>(s, next),
            vextq_s16::<4>(s, next),
            vextq_s16::<5>(s, next),
            vextq_s16::<6>(s, next),
            vextq_s16::<7>(s, next),
        ],
    )
}

/// The first eight samples of `from`; zeros if it is shorter.
#[inline]
#[target_feature(enable = "neon")]
fn front(from: &[u16]) -> int16x8_t {
    load(from.first_chunk().unwrap_or(&[0; 8]))
}

impl Places for Taps<'_> {
    type Sample = u16;

    fn plain_row(self, row: &[u16], step: usize, out: &mut [u16]) {
        wide_row(row, step, self.taps, self.most, out);
    }
}

impl Sums for Taps<'_> {
    #[inline(always)]
    fn sixteen(self, from: &[u16; 23]) -> [u16; 16] {
        // SAFETY: `self._has` says the processor has NEON.
        let halves = unsafe {
            let (first, second) = (front(from), front(from.get(8..).unwrap_or_default()));
            // The seven samples past the first sixteen, from the front.
            let last = front(from.get(15..).unwrap_or_default());
            let last = vextq_s16::<1>(last, last);
            [across(self, first, second), across(self, second, last)]
        };
        let mut made = [0; 16];
        let places = made.as_chunks_mut().0;
        places.iter_mut().zip(halves).for_each(|(to, s)| *to = s);
        made
    }

    #[inline(always)]
    fn eight(self, from: &[u16; 16]) -> [u16; 8] {
        // SAFETY: as in `sixteen`.
        unsafe { across(self, front(from), front(from.get(8..).unwrap_or_default())) }
    }
}

impl Down<8> for Taps<'_> {
    type Row = int16x8_t;
    type Two = [int16x8_t; 2];

    #[inline(always)]
    fn row(self, from: &[u16; 8]) -> int16x8_t {
        // SAFETY: `self._has` says the processor has NEON.
        unsafe { load(from) }
    }

    #[inline(always)]
    fn two(self, above: int16x8_t, below: int16x8_t) -> [int16x8_t; 2] {
        [above, below]
    }

    #[inline(always)]
    fn made(self, [[a, b], [c, d], [e, f], [g, h]]: [[int16x8_t; 2]; 4]) -> [u16; 8] {
        // SAFETY: `self._has` says the processor has NEON.
        unsafe { eight(self, [a, b, c, d, e, f, g, h]) }
    }
}

/// [`crate::simd::eight_tap_wide`] with NEON.
#[target_feature(enable = "neon")]
pub(crate) fn run(block: Block<'_, u16>, max: i32, has: Neon) {
    // SAFETY: the array holds the 16 bytes read.
    let all = unsafe { vld1q_s16(block.taps.as_ptr()) };
    let taps = Taps {
        all,
        max: vdupq_n_u16(max as u16),
        taps: block.taps,
        most: max,
        _has: has,
    };
    walk(taps, block);
}
