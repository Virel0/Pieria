//! The encoder's inner loops, for the `kernels` example to time. Not part of the crate's
//! interface.

use crate::{inter, pixels, simd, transform};

/// A line through an interpolation filter: each of `out` from eight samples of `from`.
pub fn across(from: &[u8], taps: &[i32; 8], out: &mut [i16]) {
    inter::across(from, taps, 0, out);
}

/// A line down through one: each of `out` from eight lines' samples.
pub fn down(lines: &[&[u8]; 8], taps: &[i32; 8], out: &mut [i16]) {
    inter::down(lines, taps, 0, out);
}

/// The same of a first pass's numbers.
pub fn down_wide(lines: &[&[i16]; 8], taps: &[i32; 8], out: &mut [i16]) {
    inter::down(lines, taps, 6, out);
}

/// The sum of absolute differences of two blocks `n` across.
pub fn sad(a: &[u8], b: &[u8], n: usize) -> u32 {
    pixels::sad(a.chunks_exact(n), b.chunks_exact(n), n)
}

/// The Hadamard sum of a block of differences `n` across.
pub fn satd(residual: &[i16], n: usize) -> u32 {
    pixels::satd(residual, n, true)
}

/// The forward transform of a block `n` across, in place.
pub fn forward(n: usize, block: &mut [i16], scratch: &mut [i16]) {
    transform::forward(n, 8, block, scratch);
}

/// The inverse one.
pub fn inverse(n: usize, block: &mut [i16], scratch: &mut [i16]) {
    transform::inverse(n, 8, block, scratch);
}

/// An instruction set the processor can run.
#[derive(Debug, Clone, Copy)]
pub struct Set(simd::Level);

/// Every one of them, the twins' first.
pub fn sets() -> Vec<Set> {
    simd::sets().into_iter().map(Set).collect()
}

/// The sum of the magnitudes of the Hadamard transform of 8x8 differences of samples.
pub fn hadamard(at: Set, block: &[[i16; 8]; 8]) -> u32 {
    simd::hadamard(at.0, block)
}

/// Each of `n` lines of `n` through the forward transform, rounded by `shift` bits.
pub fn along(at: Set, n: usize, shift: u32, from: &[i16], to: &mut [i16]) {
    simd::along(at.0, n, shift, from, to);
}

/// The sum of the absolute differences of two lines of bytes.
pub fn apart(at: Set, a: &[u8], b: &[u8]) -> u32 {
    simd::apart(at.0, a, b)
}

/// The forward transform with the instructions of `at`.
pub fn forward_at(at: Set, n: usize, block: &mut [i16], scratch: &mut [i16]) {
    simd::forward(at.0, n, 8, block, scratch);
}
