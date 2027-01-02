//! Vector instructions for the loops where profiling showed the encoder's time goes
//! (`docs/decisions/simd.md`), each beside its twin in plain Rust, which stays where the loop
//! belongs ([`crate::pixels`], [`crate::interp`], [`crate::deblock`]): the twin is what every other processor runs, and
//! what the tests and the `h264enc_simd` fuzz target compare these with, bit for bit.
//!
//! The only `unsafe` here is calling a function compiled for some instructions right after
//! checking at run time that the processor has them, and loads and stores of whole arrays. The
//! functions take arrays, slices and integers, never pointers.
//!
//! - **Sums of absolute differences** ([`sad`]) of a block, 16 samples at once.
//! - **Sums of samples and of their squares** ([`sums`]) in 8x8 blocks, two at once.
//! - **Sums of squared differences** ([`squares`]) on x86-64, eight samples at once in 16-bit
//!   lanes; for aarch64 the compiler makes as much of the twin.
//! - **Sums of transformed differences** ([`satd`], [`satd_4x4`], [`satd_8x8`]): the Hadamard
//!   transforms' sums and differences in 16-bit lanes, two 4x4 blocks or a line of an 8x8 one
//!   to a register; the last step is taken as the larger magnitude, as the twins take it.
//! - **The samples at half places** ([`half`]): the 6-tap filter across, down or both ways,
//!   eight columns at a time.
//! - **The forward transforms** ([`forward_4x4`], [`forward_8x8`]) in 16-bit lanes, as the
//!   twins' numbers are: two lines of four to a register on x86-64, one of eight on both.
//! - **The 8x8 inverse transform** ([`add_8x8`]) in 16-bit lanes, which its sums keep to.
//! - **Quantisation** ([`levels`]): magnitudes multiplied into 32 bits, eight at a time.
//! - **The deblocking filter** ([`luma_across`], [`luma_down`], [`chroma_across`],
//!   [`chroma_down`]) on the sixteen lines of an edge at once, in bytes, done early where no
//!   line is to be filtered; lines across a vertical edge are turned and turned back.

use crate::deblock::{self, Edge};
use crate::interp::{self, Half, Line, Plane};
use crate::{pixels, quant, transform};

#[cfg(target_arch = "aarch64")]
mod aarch64;
#[cfg(target_arch = "aarch64")]
use aarch64 as vector;
#[cfg(target_arch = "x86_64")]
mod x86;
#[cfg(target_arch = "x86_64")]
use x86 as vector;

/// Instructions the processor was found to have: the proof the functions of the
/// architecture files need before they run. Its field is private to this module and only
/// [`level`] and [`sets`] make one, each after checking the processor at run time, so
/// holding a `Level` other than the twins' means its instructions are there.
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
#[cfg(any(test, feature = "twins"))]
pub(crate) fn sets() -> Vec<Level> {
    let mut out = vec![Level(Kind::Scalar)];
    if level() != Level(Kind::Scalar) {
        out.push(level());
    }
    out
}

/// [`pixels::sad`] with the instructions of `at`.
#[inline(always)]
pub(crate) fn sad<const W: usize, const H: usize>(
    at: Level,
    source: &[[u8; W]; H],
    rows: &[&[u8; W]; H],
) -> u32 {
    match at.0 {
        Kind::Scalar => pixels::sad_twin(source, rows),
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        Kind::Vector => vector::sad(source, rows),
    }
}

/// [`pixels::sad_within`] with the instructions of `at`.
#[inline(always)]
pub(crate) fn sad_within<const W: usize, const H: usize>(
    at: Level,
    source: &[[u8; W]; H],
    lines: &[&[u8]; H],
    x: usize,
    limit: u32,
) -> u32 {
    match at.0 {
        Kind::Scalar => pixels::sad_within_twin(source, lines, x, limit),
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        Kind::Vector => vector::sad_within(source, lines, x, limit),
    }
}

/// [`pixels::sad_plane`] with the instructions of `at`.
#[inline(always)]
pub(crate) fn sad_plane<const W: usize, const H: usize>(
    at: Level,
    source: &[[u8; W]; H],
    plane: &[u8],
    start: usize,
    stride: usize,
) -> u32 {
    match at.0 {
        Kind::Scalar => pixels::sad_plane_twin(source, plane, start, stride),
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        Kind::Vector => vector::sad_plane(source, plane, start, stride),
    }
}

/// [`pixels::squares`] with the instructions of `at`.
#[inline(always)]
pub(crate) fn squares<const W: usize, const H: usize>(
    at: Level,
    a: &[[u8; W]; H],
    b: &[[u8; W]; H],
) -> u32 {
    match at.0 {
        Kind::Scalar => pixels::squares_twin(a, b),
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        Kind::Vector => vector::squares(a, b),
    }
}

/// [`pixels::sums`] with the instructions of `at`.
#[inline(always)]
pub(crate) fn sums(at: Level, y: &[[u8; 16]; 16]) -> [[u32; 2]; 4] {
    match at.0 {
        Kind::Scalar => pixels::sums_twin(y),
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        Kind::Vector => vector::sums(y),
    }
}

/// [`pixels::satd`] with the instructions of `at`.
#[inline(always)]
pub(crate) fn satd<const W: usize, const H: usize>(
    at: Level,
    a: &[[u8; W]; H],
    b: &[[u8; W]; H],
) -> u32 {
    match at.0 {
        Kind::Scalar => pixels::satd_twin(a, b),
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        Kind::Vector => vector::satd(a, b),
    }
}

/// [`pixels::satd_4x4`] with the instructions of `at`.
#[inline(always)]
pub(crate) fn satd_4x4(at: Level, a: &[[u8; 4]; 4], b: &[[u8; 4]; 4]) -> u32 {
    match at.0 {
        Kind::Scalar => pixels::satd_4x4_twin(a, b),
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        Kind::Vector => vector::satd_4x4(a, b),
    }
}

/// [`pixels::satd_8x8`] with the instructions of `at`.
#[inline(always)]
pub(crate) fn satd_8x8<const W: usize, const H: usize>(
    at: Level,
    a: &[[u8; W]; H],
    b: &[[u8; W]; H],
) -> u32 {
    match at.0 {
        Kind::Scalar => pixels::satd_8x8_twin(a, b),
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        Kind::Vector => vector::satd_8x8(a, b),
    }
}

/// Fills the first `columns` samples, 8 or 16 or two more, of `out`'s lines with a plane from
/// `lines`, five more than there are of those, with the instructions of `at`.
#[cfg(any(test, feature = "twins"))]
#[inline(always)]
pub(crate) fn half(at: Level, half: Half, lines: &[Line<'_>], columns: usize, out: &mut Plane) {
    match at.0 {
        Kind::Scalar => interp::half_twin(half, lines, out),
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        Kind::Vector => vector::half(half, lines, (0, columns), out),
    }
}

/// Fills `columns` samples, 8 or 16, of `out`'s lines from column `first` on with a plane from
/// `lines`, five more than there are of those, with the instructions of `at`: the plane's
/// samples from its own column 0 on, so `lines` begin `first` samples further right than those
/// of [`half`] for the same plane.
#[inline(always)]
pub(crate) fn half_from(
    at: Level,
    half: Half,
    lines: &[Line<'_>],
    (first, columns): (usize, usize),
    out: &mut Plane,
) {
    match at.0 {
        Kind::Scalar => interp::half_twin_from(half, lines, (first, columns), out),
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        Kind::Vector => vector::half(half, lines, (first, columns), out),
    }
}

/// [`transform::forward_4x4`] with the instructions of `at`.
#[inline(always)]
pub(crate) fn forward_4x4(at: Level, r: &[[i16; 4]; 4]) -> [i16; 16] {
    match at.0 {
        Kind::Scalar => transform::forward_4x4_twin(r),
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        Kind::Vector => vector::forward_4x4(r),
    }
}

/// [`transform::forward_8x8`] with the instructions of `at`.
#[inline(always)]
pub(crate) fn forward_8x8(at: Level, r: &[[i16; 8]; 8]) -> [i16; 64] {
    match at.0 {
        Kind::Scalar => transform::forward_8x8_twin(r),
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        Kind::Vector => vector::forward_8x8(r),
    }
}

/// [`transform::add_8x8`] with the instructions of `at`, for a `d` whose sums keep to 16 bits on
/// the way, as all do that [`crate::quant`] lets through.
#[inline(always)]
pub(crate) fn add_8x8(at: Level, d: &[i32; 64], prediction: &[[u8; 8]; 8]) -> [[u8; 8]; 8] {
    match at.0 {
        Kind::Scalar => transform::add_8x8(d, prediction),
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        Kind::Vector => vector::add_8x8(d, prediction),
    }
}

/// [`quant::levels_twin`] with the instructions of `at`.
#[inline(always)]
pub(crate) fn levels<const N: usize>(
    at: Level,
    w: &[i16; N],
    by: &[i16; N],
    rounding: (i32, u32),
) -> [i16; N] {
    match at.0 {
        Kind::Scalar => quant::levels_twin(w, by, rounding),
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        Kind::Vector => vector::levels(w, by, rounding),
    }
}

/// Filters sixteen lines across a vertical luma edge, p3 to q3, with the instructions of `at`;
/// says whether any line is filtered.
#[inline(always)]
pub(crate) fn luma_across(at: Level, lines: &mut [[u8; 8]; 16], e: &Edge) -> bool {
    match at.0 {
        Kind::Scalar => deblock::luma_across_twin(lines, e),
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        Kind::Vector => vector::luma_across(lines, e),
    }
}

/// Filters the lines p3 to q3 along a horizontal luma edge, with the instructions of `at`; says
/// whether any line is filtered.
#[inline(always)]
pub(crate) fn luma_down(at: Level, lines: &mut [[u8; 16]; 8], e: &Edge) -> bool {
    match at.0 {
        Kind::Scalar => deblock::luma_down_twin(lines, e),
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        Kind::Vector => vector::luma_down(lines, e),
    }
}

/// Filters the lines across a vertical chroma edge, p1 to q1, eight of Cb and then of Cr, with
/// the instructions of `at`; says whether any line is filtered.
#[inline(always)]
pub(crate) fn chroma_across(at: Level, lines: &mut [[u8; 4]; 16], e: &Edge) -> bool {
    match at.0 {
        Kind::Scalar => deblock::chroma_across_twin(lines, e),
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        Kind::Vector => vector::chroma_across(lines, e),
    }
}

/// Filters the lines p1 to q1 along a horizontal chroma edge, eight samples of Cb and then of
/// Cr, with the instructions of `at`; says whether any line is filtered.
#[inline(always)]
pub(crate) fn chroma_down(at: Level, lines: &mut [[u8; 16]; 4], e: &Edge) -> bool {
    match at.0 {
        Kind::Scalar => deblock::chroma_down_twin(lines, e),
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        Kind::Vector => vector::chroma_down(lines, e),
    }
}

#[cfg(test)]
mod tests;
