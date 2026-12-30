//! aarch64: NEON, which every aarch64 processor has; checked for at run time all the same.

use std::arch::aarch64::{
    int16x8_t, uint16x8_t, vabsq_s16, vaddq_s16, vaddvq_u32, vdupq_n_s16, vdupq_n_u32, vld1_u8,
    vld1q_s16, vld1q_u16, vmaxq_s16, vmovl_u8, vpadalq_u16, vreinterpretq_s16_s64,
    vreinterpretq_s16_u16, vreinterpretq_s32_s16, vreinterpretq_s64_s32, vreinterpretq_u16_s16,
    vrhaddq_u16, vst1q_u16, vsubq_s16, vsubq_u16, vtrn1q_s16, vtrn1q_s32, vtrn1q_s64, vtrn2q_s16,
    vtrn2q_s32, vtrn2q_s64,
};

use crate::pixels::Lines;
use crate::transform::{Scale, Step};

mod interp;
mod inverse;
mod levels;
mod offsets;
mod transform;

/// Calls a function compiled for NEON.
macro_rules! neon {
    ($call:expr) => {
        // SAFETY: `super` calls this only when matching a `Level` of NEON, which only
        // `super::level` and `super::sets` make, after `is_aarch64_feature_detected!("neon")`
        // said the processor has it; the function called needs nothing else.
        unsafe { $call }
    };
}

/// [`crate::pixels::hadamard_twin`] on aarch64.
#[inline(always)]
pub(super) fn hadamard(block: &[[i16; 8]; 8]) -> u32 {
    neon!(hadamard_neon(block))
}

/// [`crate::pixels::left_twin`] on aarch64, for bytes.
#[inline(always)]
pub(super) fn left_bytes(source: Lines<'_, u8>, means: [Lines<'_, u16>; 2], n: usize) -> [u32; 2] {
    #[target_feature(enable = "neon")]
    fn left(source: Lines<'_, u8>, means: [Lines<'_, u16>; 2], n: usize) -> [u32; 2] {
        left_by(source, means, n, |eight| bytes(eight))
    }
    neon!(left(source, means, n))
}

/// [`crate::pixels::left_twin`] on aarch64, for samples of two bytes.
#[inline(always)]
pub(super) fn left_words(source: Lines<'_, u16>, means: [Lines<'_, u16>; 2], n: usize) -> [u32; 2] {
    #[target_feature(enable = "neon")]
    fn left(source: Lines<'_, u16>, means: [Lines<'_, u16>; 2], n: usize) -> [u32; 2] {
        left_by(source, means, n, |eight| words(eight))
    }
    neon!(left(source, means, n))
}

/// [`crate::transform::forward_twin`] on aarch64, for blocks of 8, 16 and 32, or with `step`
/// [`crate::transform::levels_twin`].
#[inline(always)]
pub(super) fn forward(
    n: usize,
    depth: u32,
    step: Option<&Step>,
    block: &mut [i16],
    scratch: &mut [i16],
) -> bool {
    match n {
        8 => neon!(transform::forward::<8>(depth, step, block, scratch)),
        16 => neon!(transform::forward::<16>(depth, step, block, scratch)),
        _ => neon!(transform::forward::<32>(depth, step, block, scratch)),
    }
}

/// [`crate::transform::inverse_twin`] on aarch64.
#[inline(always)]
pub(super) fn inverse(n: usize, depth: u32, block: &mut [i16], scratch: &mut [i16]) {
    match (n, block.first_chunk_mut()) {
        (4, Some(block)) => neon!(inverse::inverse_4(depth, block)),
        (8, _) => neon!(inverse::inverse::<8>(depth, block, scratch)),
        (16, _) => neon!(inverse::inverse::<16>(depth, block, scratch)),
        _ => neon!(inverse::inverse::<32>(depth, block, scratch)),
    }
}

/// [`crate::transform::Scale::twin`] on aarch64, for whole eights.
#[inline(always)]
pub(super) fn scale(scale: &Scale, block: &mut [i16]) {
    neon!(inverse::scale(scale, block));
}

/// [`crate::sao::sorted_twin`] on aarch64, for bytes.
#[inline(always)]
pub(super) fn sorted(source: &[u8], line: &[u8], sides: [&[u8]; 2]) -> [[i32; 2]; 4] {
    neon!(offsets::sorted(source, line, sides))
}

/// [`crate::sao::offset_twin`] on aarch64, for bytes.
#[inline(always)]
pub(super) fn offset(line: &[u8], sides: [&[u8]; 2], by: [i8; 4], out: &mut [u8]) {
    neon!(offsets::offset(line, sides, by, out));
}

/// [`crate::scan::gathered_twin`] on aarch64.
#[inline(always)]
pub(super) fn gathered(lines: [&[i16; 4]; 4], scan: usize) -> ([i16; 16], u32) {
    neon!(levels::gathered(lines, scan))
}

/// [`crate::pixels::turn_twin`] on aarch64, for blocks of 8, 16 and 32.
#[inline(always)]
pub(super) fn turn(n: usize, block: &mut [u16]) {
    neon!(turn_by(n, block));
}

/// [`crate::inter::across_twin`] on aarch64, for bytes.
#[inline(always)]
pub(super) fn across(lines: &[&[u8]], taps: &[i32; 8], width: usize, out: &mut [i16]) {
    neon!(interp::across(lines, taps, width, out));
}

/// [`crate::inter::down_twin`] on aarch64, for bytes.
#[inline(always)]
pub(super) fn down_bytes(lines: &[&[u8]], taps: &[i32; 8], width: usize, out: &mut [i16]) {
    neon!(interp::down(lines, taps, width, out));
}

/// [`crate::inter::across_twin`] on aarch64, for samples of 10 bits.
#[inline(always)]
pub(super) fn across_deep(lines: &[&[u16]], taps: &[i32; 8], width: usize, out: &mut [i16]) {
    neon!(interp::across_deep(lines, taps, width, out));
}

/// [`crate::inter::down_twin`] on aarch64, for samples of 10 bits.
#[inline(always)]
pub(super) fn down_deep(lines: &[&[u16]], taps: &[i32; 8], width: usize, out: &mut [i16]) {
    neon!(interp::down_deep(lines, taps, width, out));
}

/// [`crate::inter::again_twin`] on aarch64.
#[inline(always)]
pub(super) fn down_again(from: &[i16], taps: &[i32; 8], width: usize, out: &mut [i16]) {
    neon!(interp::down_again(from, taps, width, out));
}

/// The first two of the three steps of the Hadamard transform of eight lines, lane by lane: what
/// is left is the sum and the difference of each two that follow each other.
#[inline]
#[target_feature(enable = "neon")]
fn two_steps([a, b, c, d, e, f, g, h]: [int16x8_t; 8]) -> [int16x8_t; 8] {
    let both = |a, b| (vaddq_s16(a, b), vsubq_s16(a, b));
    let ((a, e), (b, f), (c, g), (d, h)) = (both(a, e), both(b, f), both(c, g), both(d, h));
    let ((a, c), (b, d), (e, g), (f, h)) = (both(a, c), both(b, d), both(e, g), both(f, h));
    [a, b, c, d, e, f, g, h]
}

/// Lines for columns.
#[inline]
#[target_feature(enable = "neon")]
fn turned([a, b, c, d, e, f, g, h]: [int16x8_t; 8]) -> [int16x8_t; 8] {
    let pairs = |a, b| {
        let (first, second) = (vtrn1q_s16(a, b), vtrn2q_s16(a, b));
        (vreinterpretq_s32_s16(first), vreinterpretq_s32_s16(second))
    };
    let ((a, b), (c, d), (e, f), (g, h)) = (pairs(a, b), pairs(c, d), pairs(e, f), pairs(g, h));
    let fours = |a, b| {
        let (first, second) = (vtrn1q_s32(a, b), vtrn2q_s32(a, b));
        (vreinterpretq_s64_s32(first), vreinterpretq_s64_s32(second))
    };
    let ((a, c), (b, d), (e, g), (f, h)) = (fours(a, c), fours(b, d), fours(e, g), fours(f, h));
    let eights = |a, b| {
        let (first, second) = (vtrn1q_s64(a, b), vtrn2q_s64(a, b));
        (vreinterpretq_s16_s64(first), vreinterpretq_s16_s64(second))
    };
    let ((a, e), (b, f), (c, g), (d, h)) = (eights(a, e), eights(b, f), eights(c, g), eights(d, h));
    [a, b, c, d, e, f, g, h]
}

/// The block 8 across that starts at `at` in a block `n` across.
#[inline]
#[target_feature(enable = "neon")]
fn square(block: &[u16], n: usize, at: usize) -> [int16x8_t; 8] {
    std::array::from_fn(
        |k| match block.get(at + k * n..).and_then(<[u16]>::first_chunk) {
            Some(line) => vreinterpretq_s16_u16(words(line)),
            None => vdupq_n_s16(0),
        },
    )
}

/// Writes one back.
#[inline]
#[target_feature(enable = "neon")]
fn set_square(block: &mut [u16], n: usize, at: usize, lines: [int16x8_t; 8]) {
    for (k, line) in lines.into_iter().enumerate() {
        if let Some(to) = block
            .get_mut(at + k * n..)
            .and_then(<[u16]>::first_chunk_mut::<8>)
        {
            // SAFETY: the array takes the 16 bytes written.
            unsafe { vst1q_u16(to.as_mut_ptr(), vreinterpretq_u16_s16(line)) };
        }
    }
}

/// Lines for columns, each two blocks of 8x8 across the diagonal from each other at a time.
#[inline]
#[target_feature(enable = "neon")]
fn turn_by(n: usize, block: &mut [u16]) {
    for y in (0..n).step_by(8) {
        for x in (0..=y).step_by(8) {
            let (low, high) = (x * n + y, y * n + x);
            let (a, b) = (square(block, n, low), square(block, n, high));
            set_square(block, n, low, turned(b));
            set_square(block, n, high, turned(a));
        }
    }
}

/// [`hadamard`] of a block.
#[inline]
#[target_feature(enable = "neon")]
fn hadamard_neon(block: &[[i16; 8]; 8]) -> u32 {
    // SAFETY: each array holds the 8 numbers read.
    let load = |line: &[i16; 8]| unsafe { vld1q_s16(line.as_ptr()) };
    sum_of(block.each_ref().map(load))
}

/// The sum of the magnitudes of the Hadamard transform of eight lines of differences of samples
/// of up to 10 bits. Those come to at most 32,736 a lane before the last step, so 16 bits hold
/// them, and the last step is left out: the magnitudes of a sum and a difference together are
/// twice the larger magnitude of the two numbers.
#[inline]
#[target_feature(enable = "neon")]
fn sum_of(lines: [int16x8_t; 8]) -> u32 {
    let [a, b, c, d, e, f, g, h] = two_steps(lines);
    let both = |a, b| [vaddq_s16(a, b), vsubq_s16(a, b)];
    let ([a, b], [c, d], [e, f], [g, h]) = (both(a, b), both(c, d), both(e, f), both(g, h));
    let mut sum = vdupq_n_u32(0);
    for [a, b] in two_steps(turned([a, b, c, d, e, f, g, h]))
        .as_chunks::<2>()
        .0
    {
        let larger = vmaxq_s16(vabsq_s16(*a), vabsq_s16(*b));
        sum = vpadalq_u16(sum, vreinterpretq_u16_s16(larger));
    }
    2 * vaddvq_u32(sum)
}

/// Eight samples of two bytes.
#[inline]
#[target_feature(enable = "neon")]
fn words(from: &[u16; 8]) -> uint16x8_t {
    // SAFETY: the array holds the 8 numbers read.
    unsafe { vld1q_u16(from.as_ptr()) }
}

/// Eight bytes as 16-bit numbers.
#[inline]
#[target_feature(enable = "neon")]
fn bytes(from: &[u8; 8]) -> uint16x8_t {
    // SAFETY: the array holds the 8 bytes read.
    vmovl_u8(unsafe { vld1_u8(from.as_ptr()) })
}

#[inline]
#[target_feature(enable = "neon")]
fn left_by<S: Copy>(
    source: Lines<'_, S>,
    [a, b]: [Lines<'_, u16>; 2],
    n: usize,
    sample: impl Fn(&[S; 8]) -> uint16x8_t,
) -> [u32; 2] {
    let one = a.same(b);
    let (mut sum, mut most) = (0, 0);
    for y in (0..n).step_by(8) {
        let (source, a) = (source.eight(y, n), a.eight(y, n));
        let b = if one { a } else { b.eight(y, n) };
        for x in 0..n / 8 {
            let mut lines = [vdupq_n_s16(0); 8];
            let from = source.iter().zip(a.iter().zip(&b));
            for (to, (source, (a, b))) in lines.iter_mut().zip(from) {
                if let (Some(source), Some(a), Some(b)) = (source.get(x), a.get(x), b.get(x)) {
                    let mean = vrhaddq_u16(words(a), words(b));
                    *to = vreinterpretq_s16_u16(vsubq_u16(sample(source), mean));
                }
            }
            let part = sum_of(lines);
            sum += part;
            most = most.max(part);
        }
    }
    [sum, most]
}
