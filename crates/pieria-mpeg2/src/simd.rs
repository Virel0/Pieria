//! The vector instructions the decoder's busiest loops use where a benchmark showed a gain
//! (`docs/decisions/simd.md`), each beside its twin, the plain Rust code that does the same
//! work: the twin is what every processor without the instructions runs, and what the tests
//! and the `mpeg2_twins` fuzz target compare these with, bit for bit.
//!
//! The only `unsafe` here and in the modules for each processor is calling a function compiled
//! for some instructions, right after checking at run time that the processor has them (SSE4.1
//! on x86-64, NEON on aarch64), loading from an array of the length loaded and storing past the
//! caches to one, asking for a sample ahead of time, and in [`rows`],
//! the one checked type that reads and writes lines of a plane where they lie. The functions
//! take arrays, slices and integers, never pointers.
//!
//! - **The inverse DCT added to its prediction** ([`idct_add`]): the three ways of
//!   `crate::idct` (a DC term and (7, 7) alone, a few coefficients summed basis by basis, or
//!   rows then columns), four samples to a register, each sample taking the twin's
//!   single-precision operations in the twin's order (no fused multiply-add), so the sums are
//!   the twin's bits; then the same integers, saturated to 16 bits, and added to the prediction
//!   with saturation, which gives what the twin's saturating to [-256, 255] first does.
//! - **Predictions** ([`lines`], [`lines_pair`]): a line of 8 or 16 samples at a time, the mean
//!   of two by a rounding halving add, `(a + b + 1) >> 1` exactly, of four in 16 bits; both
//!   chroma blocks of a macroblock together, a line of each in one register. Every read is
//!   checked against its plane before the first line, and anything out of place is left to the
//!   twin, `crate::predict::width`.
//! - **Quarter-sample predictions** of MPEG-4 Part 2 ([`quarter`]): the eight taps' products and
//!   their sum in 16 bits, which no sum of them passes, eight half samples at a time.
//! - **Samples past the caches** ([`stream`]): whole cache lines of a block put together elsewhere,
//!   with stores the caches don't keep, and a fence after the block.
//! - **Samples asked for ahead of time** ([`fetch`]): a hint, which has no twin.
//! - **Rounding a sum** to an integer, halves to even, by the processor's rounding instruction,
//!   which gives the integer the twin's adding and taking away 1.5 × 2^23 gives.

use crate::block::Block;
use crate::idct;
use crate::predict::{Halves, Planes, PlanesMut, Target, View};
use crate::quarter::Quarter;

#[cfg(target_arch = "aarch64")]
mod aarch64;
#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
mod rows;
#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
mod taps;
#[cfg(target_arch = "x86_64")]
mod x86;

/// Whether this processor runs the code for wider instructions.
pub(crate) fn wide() -> bool {
    #[cfg(target_arch = "x86_64")]
    return x86::has_sse41();
    #[cfg(target_arch = "aarch64")]
    return aarch64::has_neon();
    #[allow(unreachable_code)]
    false
}

/// Where a block of samples goes: the 8 lines of `data` from `offset`, `stride` apart, added to
/// the prediction there, or put there for an `intra` block.
#[derive(Debug)]
pub(crate) struct Dest<'a> {
    pub(crate) data: &'a mut [u8],
    pub(crate) offset: usize,
    pub(crate) stride: usize,
    pub(crate) intra: bool,
}

/// The inverse DCT of `block` added to `dest` and saturated, if no sample lies within
/// [`idct::margin`] of a half; if one does, nothing is written and the answer is false, for the
/// caller to take the exact way. Blocks of nothing but a DC term and (7, 7) take
/// [`idct::dc_and_corner`]'s way, those of at most [`idct::SPARSE`] coefficients
/// [`idct::sparse`]'s, any other [`idct::general`]'s.
#[inline]
pub(crate) fn idct_add(block: &Block, dest: &mut Dest<'_>) -> bool {
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse41() {
        // SAFETY: `has_sse41` just said this processor has SSE4.1, all `idct_add` is compiled
        // for.
        return unsafe { x86::idct_add(block, dest) };
    }
    #[cfg(target_arch = "aarch64")]
    if aarch64::has_neon() {
        // SAFETY: `has_neon` just said this processor has NEON, all `idct_add` is compiled for.
        return unsafe { aarch64::idct_add(block, dest) };
    }
    idct_add_twin(block, dest)
}

/// The way [`idct_add`] takes for a block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Way {
    /// Its DC term and (7, 7): those two coefficients.
    Corner(i32, i32),
    /// Its listed coefficients.
    Sparse,
    General,
}

/// Which way [`idct_add`] takes for `block`.
#[inline]
pub(crate) fn way(block: &Block) -> Way {
    if idct::dc_only(&block.f, block.rows, block.cols) {
        Way::Corner(
            block.f.first().copied().unwrap_or(0),
            block.f.last().copied().unwrap_or(0),
        )
    } else if block.count <= idct::SPARSE {
        Way::Sparse
    } else {
        Way::General
    }
}

/// [`idct_add`]'s twin.
pub(crate) fn idct_add_twin(block: &Block, dest: &mut Dest<'_>) -> bool {
    let mut out = [0; 64];
    let mut near = [0; 8];
    let margin = idct::margin(block.sum);
    match way(block) {
        Way::Corner(f, c) => idct::dc_and_corner(f, c, margin, &mut out, &mut near),
        Way::Sparse => {
            let list = block.list.get(..block.count).unwrap_or_default();
            idct::sparse(&block.f, list, margin, &mut out, &mut near);
        }
        Way::General => idct::general(&block.f, block.rows, margin, &mut out, &mut near),
    }
    if near != [0; 8] {
        return false;
    }
    crate::reconstruct::add(dest.data, dest.offset, dest.stride, &out, dest.intra);
    true
}

/// The prediction of a block `W` samples wide (8 or 16) from `src` at (x, y), every sample it
/// reads inside the plane, `flags` the half-sample flags across and down and whether to
/// average with what `t` holds, its means rounded down with `DOWN`: [`crate::predict::width`], with wider instructions where this
/// processor has them.
#[inline]
pub(crate) fn lines<const W: usize, const DOWN: bool>(
    src: &View<'_>,
    x: usize,
    y: usize,
    flags: (bool, bool, bool),
    t: &mut Target<'_>,
) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse41() {
        // SAFETY: `has_sse41` just said this processor has SSE4.1, all `lines` is compiled for.
        unsafe { x86::lines::<W, DOWN>(src, x, y, flags, t) };
        return;
    }
    #[cfg(target_arch = "aarch64")]
    if aarch64::has_neon() {
        // SAFETY: `has_neon` just said this processor has NEON, all `lines` is compiled for.
        unsafe { aarch64::lines::<W, DOWN>(src, x, y, flags, t) };
        return;
    }
    crate::predict::width::<W, DOWN>(src, x, y, flags, t);
}

/// [`lines`] for two blocks 8 samples wide at the same place in two planes of the same shape,
/// both chroma planes: [`crate::predict::width`] for each, with wider instructions where this
/// processor has them, which take a line of each plane at once.
#[inline]
pub(crate) fn lines_pair<const DOWN: bool>(
    src: [&View<'_>; 2],
    x: usize,
    y: usize,
    flags: (bool, bool, bool),
    t: [&mut Target<'_>; 2],
) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse41() {
        // SAFETY: `has_sse41` just said this processor has SSE4.1, all `lines_pair` is
        // compiled for.
        unsafe { x86::lines_pair::<DOWN>(src, x, y, flags, t) };
        return;
    }
    #[cfg(target_arch = "aarch64")]
    if aarch64::has_neon() {
        // SAFETY: `has_neon` just said this processor has NEON, all `lines_pair` is compiled
        // for.
        unsafe { aarch64::lines_pair::<DOWN>(src, x, y, flags, t) };
        return;
    }
    let [cb, cr] = t;
    crate::predict::width::<8, DOWN>(src[0], x, y, flags, cb);
    crate::predict::width::<8, DOWN>(src[1], x, y, flags, cr);
}

/// The prediction of a whole macroblock's three blocks, where its planes hold every sample it may
/// read, and whether they do: [`crate::predict::macroblock`], with wider instructions where this
/// processor has them.
#[inline]
pub fn macroblock(src: &Planes<'_>, by: Halves, to: &mut PlanesMut<'_>) -> bool {
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse41() {
        // SAFETY: `has_sse41` just said this processor has SSE4.1, all `macroblock` is compiled
        // for.
        return unsafe { x86::macroblock(src, by, to) };
    }
    crate::predict::macroblock(src, by, to)
}

/// The prediction of a block `W` samples wide (8 or 16) and 8 or 16 lines high from `src` at (x, y)
/// moved by quarters of a sample: [`crate::quarter::predict`], with wider instructions where this
/// processor has them.
#[inline]
pub(crate) fn quarter<const W: usize>(
    src: &View<'_>,
    at: (usize, usize),
    by: Quarter,
    t: &mut Target<'_>,
) {
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse41() {
        // SAFETY: `has_sse41` just said this processor has SSE4.1, all `quarter` is compiled for.
        unsafe { x86::quarter::<W>(src, at, by, t) };
        return;
    }
    #[cfg(target_arch = "aarch64")]
    if aarch64::has_neon() {
        // SAFETY: `has_neon` just said this processor has NEON, all `quarter` is compiled for.
        unsafe { aarch64::quarter::<W>(src, at, by, t) };
        return;
    }
    crate::quarter::predict::<W>(src, at, by, t);
}

/// Has the processor fetch the first `across` samples of each line of `lines`, `stride` apart, for
/// code to come. Nothing is read that a program sees.
#[inline]
pub fn fetch(lines: &[u8], stride: usize, across: usize) {
    #[cfg(target_arch = "x86_64")]
    x86::fetch(lines, stride, across);
    #[cfg(not(target_arch = "x86_64"))]
    let _ = (lines, stride, across);
}

/// Copies `from` to the start of each line of `to`, `stride` apart, as far as those hold `W`
/// samples: past the processor's caches, for samples not read soon, where it can and `W` samples
/// from the line's start are whole lines of the caches.
#[inline]
pub fn stream<const W: usize>(from: &[[u8; W]], to: &mut [u8], stride: usize) {
    const { assert!(W.is_multiple_of(64)) };
    #[cfg(target_arch = "x86_64")]
    if x86::has_sse41() {
        // SAFETY: `has_sse41` just said this processor has SSE4.1, all `stream` is compiled for.
        unsafe { x86::stream(from, to, stride) };
        return;
    }
    stream_twin(from, to, stride);
}

/// [`stream`]'s twin.
pub(crate) fn stream_twin<const W: usize>(from: &[[u8; W]], to: &mut [u8], stride: usize) {
    for (from, to) in rows_of(from, to, stride) {
        *to = *from;
    }
}

/// The lines of `from` beside those of `to`, `stride` apart, they are for.
#[inline(always)]
fn rows_of<'a, const W: usize>(
    from: &'a [[u8; W]],
    to: &'a mut [u8],
    stride: usize,
) -> impl Iterator<Item = (&'a [u8; W], &'a mut [u8; W])> {
    let to = to
        .chunks_mut(stride.max(1))
        .map_while(<[u8]>::first_chunk_mut);
    from.iter().zip(to)
}

#[cfg(test)]
mod tests;
