//! Vector instructions for the loops where a benchmark showed that the compiler's own vector
//! code falls short (`docs/decisions/simd.md`), each beside its twin in plain Rust, which stays
//! where the loop belongs ([`crate::pixels`], [`crate::transform`]): the twin is what every other
//! processor runs, and what the tests and the `hevcenc_simd` fuzz target compare these with, bit
//! for bit.
//!
//! The only `unsafe` here is calling a function compiled for some instructions right after
//! checking at run time that the processor has them, loads of whole arrays, and the rows of a
//! block where they lie, checked once (`simd/rows.rs`). The functions take arrays, slices and
//! integers, never pointers.
//!
//! - **Hadamard sums** ([`hadamard`]) of 8x8 differences of samples, in 16-bit lanes, a line to
//!   a register: down the columns, turned, and down again. What a prediction leaves of a whole
//!   block goes from the samples to the sums in registers ([`left_bytes`], [`left_words`]).
//! - **A residual's levels** ([`levels`]): the transforms eight columns at a time, as sums of
//!   products of 16-bit numbers, without the blocks, lines and columns that can't hold levels.
//! - **The way back** ([`scale`], [`inverse`]), by the same sums.
//! - **Sums of absolute differences** of whole blocks ([`sad`]) and, on aarch64, of samples of 10
//!   bits ([`sad_deep`]); of a line of bytes ([`apart`]) on x86-64, whose baseline instructions
//!   the compiler's vector code is held to.
//! - **Sample adaptive offset** of lines of bytes: sorting them ([`sorted`]) and adding the
//!   offsets ([`offset`]).
//! - **Lines for columns** ([`turn`]) of a square block, eight by eight.
//! - **Squared differences** of bytes ([`squares`]) and, on aarch64, of samples of 10 bits
//!   ([`squares_deep`]).
//! - **What the look ahead asks** of blocks of 8x8 bytes, on x86-64: absolute differences
//!   ([`sad8`]), squared ones ([`squares8`]), those to places half a sample off ([`near8`]), and
//!   sums of samples and of their squares ([`spread8`]).
//! - **Levels in the scan's order** ([`gathered`]), a sub-block at a time.
//! - **Interpolation** of whole blocks of samples of 8 bits, across ([`across`]) and down
//!   ([`down`]), and of 10 ([`across_deep`], [`down_deep`]), and down again ([`down_again`]) of
//!   16-bit numbers.

use crate::pixels::Lines;
use crate::transform::{Scale, Step};
use crate::{inter, look, pixels, sao, scan, transform};

#[cfg(target_arch = "aarch64")]
mod aarch64;
#[cfg(target_arch = "aarch64")]
use aarch64 as vector;
#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
mod rows;
#[cfg(target_arch = "x86_64")]
mod x86;
#[cfg(target_arch = "x86_64")]
use x86 as vector;

/// Instructions the processor was found to have: the proof the functions of the architecture
/// files need before they run. Its field is private to this module and only [`level`] and
/// [`sets`] make one, each after checking the processor at run time, so holding a `Level` other
/// than the twins' means its instructions are there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Level(Kind);

/// The instruction sets the module has code for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// The twins, which every processor runs.
    Scalar,
    /// aarch64's NEON or x86-64's SSE4.1.
    #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
    Vector,
}

/// The best instructions the processor has. The standard library looks once and remembers.
#[inline(always)]
pub(crate) fn level() -> Level {
    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("neon") {
        return Level(Kind::Vector);
    }
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("sse4.1") {
        return Level(Kind::Vector);
    }
    Level(Kind::Scalar)
}

/// Every level the processor can run, the twins first: for the tests and the fuzz target,
/// which compare each with the twins.
#[cfg(any(test, feature = "kernels"))]
pub(crate) fn sets() -> Vec<Level> {
    let mut out = vec![Level(Kind::Scalar)];
    if level() != Level(Kind::Scalar) {
        out.push(level());
    }
    out
}

/// [`pixels::hadamard_twin`] with the instructions of `at`: the sum of the magnitudes of the
/// Hadamard transform of `block`, whose numbers are differences of samples of up to 10 bits.
#[inline(always)]
pub(crate) fn hadamard(at: Level, block: &[[i16; 8]; 8]) -> u32 {
    match at.0 {
        Kind::Scalar => pixels::hadamard_twin(block),
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        Kind::Vector => vector::hadamard(block),
    }
}

/// [`transform::along_twin`] with the instructions of `at`: each of the `n` lines of `n` of
/// `from` through the forward transform into `to`, rounding by `shift` bits.
#[cfg(any(test, feature = "kernels"))]
#[inline(always)]
pub(crate) fn along(at: Level, n: usize, shift: u32, from: &[i16], to: &mut [i16]) {
    match at.0 {
        #[cfg(target_arch = "x86_64")]
        Kind::Vector if n >= 8 => vector::along(n, shift, from, to),
        _ => transform::along_twin(n, shift, from, to),
    }
}

/// [`pixels::apart_twin`] with the instructions of `at`: the sum of the absolute differences
/// of the bytes of `a` and `b`, as many as the shorter holds.
#[inline(always)]
pub(crate) fn apart(at: Level, a: &[u8], b: &[u8]) -> u32 {
    match at.0 {
        #[cfg(target_arch = "x86_64")]
        Kind::Vector => vector::apart(a, b),
        _ => pixels::apart_twin(a, b),
    }
}

/// [`transform::forward_twin`] with the instructions of `at`: the forward transform of the
/// residual `block` of `depth` bits, `n` lines of `n`.
#[cfg(any(test, feature = "kernels"))]
#[inline(always)]
pub(crate) fn forward(at: Level, n: usize, depth: u32, block: &mut [i16], scratch: &mut [i16]) {
    match at.0 {
        #[cfg(target_arch = "x86_64")]
        Kind::Vector => _ = vector::forward(n, depth, None, block, scratch),
        #[cfg(target_arch = "aarch64")]
        Kind::Vector if n >= 8 => _ = vector::forward(n, depth, None, block, scratch),
        _ => transform::forward_twin(n, depth, block, scratch),
    }
}

/// [`transform::levels_twin`] with the instructions of `at`: the levels of the residual
/// `block`, and whether there are any.
#[inline(always)]
pub(crate) fn levels(
    at: Level,
    (n, depth): (usize, u32),
    step: &Step,
    block: &mut [i16],
    scratch: &mut [i16],
) -> bool {
    match at.0 {
        #[cfg(target_arch = "x86_64")]
        Kind::Vector => vector::forward(n, depth, Some(step), block, scratch),
        #[cfg(target_arch = "aarch64")]
        Kind::Vector if n >= 8 => vector::forward(n, depth, Some(step), block, scratch),
        _ => transform::levels_twin((n, depth), step, block, scratch),
    }
}

/// [`pixels::sad_twin`] of samples of 8 bits with the instructions of `at`.
#[inline(always)]
pub(crate) fn sad(
    at: Level,
    a: Lines<'_, u8>,
    b: Lines<'_, u8>,
    size: [usize; 2],
    most: u64,
) -> u32 {
    match at.0 {
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        Kind::Vector if matches!(size[0], 8 | 16 | 32 | 64) => vector::sad(a, b, size, most),
        _ => pixels::sad_twin(a, b, size, most),
    }
}

/// [`look::sad_twin`] with the instructions of `at`.
#[inline(always)]
pub(crate) fn sad8(at: Level, a: Lines<'_, u8>, b: Lines<'_, u8>) -> u32 {
    match at.0 {
        #[cfg(target_arch = "x86_64")]
        Kind::Vector => vector::sad8(a, b),
        _ => look::sad_twin(a, b),
    }
}

/// [`look::squares_twin`] with the instructions of `at`.
#[inline(always)]
pub(crate) fn squares8(at: Level, a: Lines<'_, u8>, b: Lines<'_, u8>) -> u32 {
    match at.0 {
        #[cfg(target_arch = "x86_64")]
        Kind::Vector => vector::squares8(a, b),
        _ => look::squares_twin(a, b),
    }
}

/// [`look::near_twin`] with the instructions of `at`.
#[inline(always)]
pub(crate) fn near8(at: Level, block: Lines<'_, u8>, around: Lines<'_, u8>) -> [u32; 8] {
    match at.0 {
        #[cfg(target_arch = "x86_64")]
        Kind::Vector => vector::near8(block, around),
        _ => look::near_twin(block, around),
    }
}

/// [`look::spread_twin`] with the instructions of `at`.
#[inline(always)]
pub(crate) fn spread8(at: Level, block: Lines<'_, u8>) -> [u32; 2] {
    match at.0 {
        #[cfg(target_arch = "x86_64")]
        Kind::Vector => vector::spread8(block),
        _ => look::spread_twin(block),
    }
}

/// [`pixels::sad_twin`] of samples of up to 10 bits in two bytes with the instructions of `at`.
#[inline(always)]
pub(crate) fn sad_deep(
    at: Level,
    a: Lines<'_, u16>,
    b: Lines<'_, u16>,
    size: [usize; 2],
    most: u64,
) -> u32 {
    match at.0 {
        #[cfg(target_arch = "aarch64")]
        Kind::Vector if matches!(size[0], 8 | 16 | 32 | 64) => vector::sad_deep(a, b, size, most),
        _ => pixels::sad_twin(a, b, size, most),
    }
}

/// [`pixels::left_twin`] of samples of 8 bits with the instructions of `at`.
#[inline(always)]
pub(crate) fn left_bytes(
    at: Level,
    source: Lines<'_, u8>,
    means: [Lines<'_, u16>; 2],
    n: usize,
) -> [u32; 2] {
    match at.0 {
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        Kind::Vector => vector::left_bytes(source, means, n),
        _ => pixels::left_twin(source, means, n),
    }
}

/// [`pixels::left_twin`] of samples of up to 10 bits in two bytes with the instructions of
/// `at`.
#[inline(always)]
pub(crate) fn left_words(
    at: Level,
    source: Lines<'_, u16>,
    means: [Lines<'_, u16>; 2],
    n: usize,
) -> [u32; 2] {
    match at.0 {
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        Kind::Vector => vector::left_words(source, means, n),
        _ => pixels::left_twin(source, means, n),
    }
}

/// [`sao::sorted_twin`] of samples of 8 bits with the instructions of `at`.
#[inline(always)]
pub(crate) fn sorted(at: Level, source: &[u8], line: &[u8], sides: [&[u8]; 2]) -> [[i32; 2]; 4] {
    match at.0 {
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        Kind::Vector => vector::sorted(source, line, sides),
        Kind::Scalar => sao::sorted_twin(source, line, sides),
    }
}

/// [`sao::offset_twin`] of samples of 8 bits with the instructions of `at`.
#[inline(always)]
pub(crate) fn offset(at: Level, line: &[u8], sides: [&[u8]; 2], by: [i8; 4], out: &mut [u8]) {
    match at.0 {
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        Kind::Vector => vector::offset(line, sides, by, out),
        Kind::Scalar => sao::offset_twin(line, sides, by, 8, out),
    }
}

/// [`pixels::squares_twin`] of samples of 8 bits with the instructions of `at`, which on x86-64
/// pay in blocks of 16 and up.
#[inline(always)]
pub(crate) fn squares(at: Level, from: Lines<'_, u8>, other: Lines<'_, u16>, n: usize) -> u64 {
    match at.0 {
        #[cfg(target_arch = "x86_64")]
        Kind::Vector if n >= 16 => vector::squares(from, other, n),
        #[cfg(target_arch = "aarch64")]
        Kind::Vector if n >= 8 => vector::squares(from, other, n),
        _ => pixels::squares_twin(from, other, n),
    }
}

/// [`pixels::squares_twin`] of samples of up to 10 bits in two bytes with the instructions of
/// `at`.
#[inline(always)]
pub(crate) fn squares_deep(
    at: Level,
    from: Lines<'_, u16>,
    other: Lines<'_, u16>,
    n: usize,
) -> u64 {
    match at.0 {
        #[cfg(target_arch = "aarch64")]
        Kind::Vector if n >= 8 => vector::squares_deep(from, other, n),
        _ => pixels::squares_twin(from, other, n),
    }
}

/// [`scan::gathered_twin`] with the instructions of `at`: the levels of a sub-block in the
/// order of `scan`, and a bit for each that isn't zero.
#[inline(always)]
pub(crate) fn gathered(at: Level, lines: [&[i16; 4]; 4], scan: usize) -> ([i16; 16], u32) {
    match at.0 {
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        Kind::Vector => vector::gathered(lines, scan),
        Kind::Scalar => scan::gathered_twin(lines, scan),
    }
}

/// Where the bytes of a sub-block's levels are in the scan's order, for a shuffle of its lines
/// one after the other: those of the first eight levels, and of the last.
#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
#[allow(clippy::indexing_slicing, reason = "worked out at compile time")]
const fn places(scan: usize) -> [[u8; 16]; 2] {
    let order = scan::within(scan);
    let mut out = [[0; 16]; 2];
    let mut n = 0;
    while n < 16 {
        let [x, y] = order[n];
        out[n / 8][n % 8 * 2] = (y * 4 + x) * 2;
        out[n / 8][n % 8 * 2 + 1] = (y * 4 + x) * 2 + 1;
        n += 1;
    }
    out
}

/// [`pixels::turn_twin`] with the instructions of `at`: lines for columns.
#[inline(always)]
pub(crate) fn turn(at: Level, n: usize, block: &mut [u16]) {
    match at.0 {
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        Kind::Vector if n >= 8 => vector::turn(n, block),
        _ => pixels::turn_twin(n, block),
    }
}

/// [`Scale::twin`] with the instructions of `at`: scales the levels `block`, a multiple of 8,
/// back to coefficients.
#[inline(always)]
pub(crate) fn scale(at: Level, scale: &Scale, block: &mut [i16]) {
    match at.0 {
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        Kind::Vector => vector::scale(scale, block),
        Kind::Scalar => scale.twin(block),
    }
}

/// [`transform::inverse_twin`] with the instructions of `at`: the inverse transform of the
/// coefficients `block`, `n` lines of `n`.
#[inline(always)]
pub(crate) fn inverse(at: Level, n: usize, depth: u32, block: &mut [i16], scratch: &mut [i16]) {
    match at.0 {
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        Kind::Vector => vector::inverse(n, depth, block, scratch),
        Kind::Scalar => transform::inverse_twin(n, depth, block, scratch),
    }
}

/// Whether the interpolation kernels take a block `width` across: they go by eight columns, or
/// by four.
#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
fn taken(width: usize, out: &[i16]) -> bool {
    // Those of x86-64 go down by two lines.
    let whole = cfg!(target_arch = "aarch64") || (out.len() / width).is_multiple_of(2);
    (width >= 8 || width == 4) && whole
}

/// [`inter::across_twin`] of samples of 8 bits with the instructions of `at`: each of `lines`
/// through the filter `taps` into a line of `out`, `width` across.
#[inline(always)]
pub(crate) fn across(at: Level, lines: &[&[u8]], taps: &[i32; 8], width: usize, out: &mut [i16]) {
    match at.0 {
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        Kind::Vector if width >= 8 || width == 4 => vector::across(lines, taps, width, out),
        _ => inter::across_twin(lines, taps, 0, width, out),
    }
}

/// [`inter::down_twin`] of samples of 8 bits with the instructions of `at`: a line of `out`,
/// `width` across, from each eight of `lines` through the filter `taps`.
#[inline(always)]
pub(crate) fn down(at: Level, lines: &[&[u8]], taps: &[i32; 8], width: usize, out: &mut [i16]) {
    match at.0 {
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        Kind::Vector if taken(width, out) => vector::down_bytes(lines, taps, width, out),
        _ => inter::down_twin(lines, taps, 0, width, out),
    }
}

/// [`inter::across_twin`] of samples of 10 bits with the instructions of `at`.
#[inline(always)]
pub(crate) fn across_deep(
    at: Level,
    lines: &[&[u16]],
    taps: &[i32; 8],
    width: usize,
    out: &mut [i16],
) {
    match at.0 {
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        Kind::Vector if width >= 8 || width == 4 => vector::across_deep(lines, taps, width, out),
        _ => inter::across_twin(lines, taps, 2, width, out),
    }
}

/// [`inter::down_twin`] of samples of 10 bits with the instructions of `at`.
#[inline(always)]
pub(crate) fn down_deep(
    at: Level,
    lines: &[&[u16]],
    taps: &[i32; 8],
    width: usize,
    out: &mut [i16],
) {
    match at.0 {
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        Kind::Vector if taken(width, out) => vector::down_deep(lines, taps, width, out),
        _ => inter::down_twin(lines, taps, 2, width, out),
    }
}

/// [`inter::again_twin`] with the instructions of `at`: a line of `out`, `width` across, from
/// each eight of the lines of `from`, which another filter left.
#[inline(always)]
pub(crate) fn down_again(at: Level, from: &[i16], taps: &[i32; 8], width: usize, out: &mut [i16]) {
    match at.0 {
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        Kind::Vector if taken(width, out) => vector::down_again(from, taps, width, out),
        _ => inter::again_twin(from, taps, width, out),
    }
}

#[cfg(test)]
mod tests;
