//! The encoder's inner loops, for the `kernels` example to time. Not part of the crate's
//! interface.

use crate::{inter, pixels, transform};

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
    pixels::satd(residual, n)
}

/// The forward transform of a block `n` across, in place.
pub fn forward(n: usize, block: &mut [i16], scratch: &mut [i16]) {
    transform::forward(n, 8, block, scratch);
}

/// The inverse one.
pub fn inverse(n: usize, block: &mut [i16], scratch: &mut [i16]) {
    transform::inverse(n, 8, block, scratch);
}
