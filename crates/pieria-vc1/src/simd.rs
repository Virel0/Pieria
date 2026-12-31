//! The loops that vector instructions take over (`docs/decisions/simd.md`): interpolation, the
//! inverse transforms, adding what they give to samples, and the loop filter, each beside its
//! twin in plain Rust. The kernels are written once ([`interpolation`], [`residue`], [`edges`])
//! over the few instructions a file for each architecture names.

#[cfg(target_arch = "aarch64")]
mod aarch64;
#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
mod edges;
#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
mod interpolation;
#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
mod residue;
mod window;
#[cfg(target_arch = "x86_64")]
mod x86;

#[cfg(target_arch = "aarch64")]
use aarch64 as ops;
#[cfg(target_arch = "x86_64")]
use x86 as ops;

use crate::deblock;
use crate::frame;
use crate::mc::{self, MAX};
use crate::transform::{self, Block};
use window::Window;

/// `$vector` where the processor has the instructions, which is what its `unsafe` needs, else
/// `$twin`.
macro_rules! either {
    ($vector:expr, $twin:expr) => {{
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        if ops::has_vectors() {
            // SAFETY: the function is compiled for the instructions `has_vectors` has just said the
            // processor has, and asks for nothing else.
            return unsafe { $vector };
        }
        $twin
    }};
}

/// Where a prediction's samples come from: `data`, the block's first sample at `at`, its lines
/// `stride` apart.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Source<'a> {
    pub(crate) data: &'a [u8],
    pub(crate) at: usize,
    pub(crate) stride: usize,
}

/// Where a prediction's samples go: into `data`, the block's first at `at`, its lines `pitch`
/// apart.
#[derive(Debug)]
pub(crate) struct Place<'a> {
    pub(crate) data: &'a mut [u8],
    pub(crate) at: usize,
    pub(crate) pitch: usize,
}

impl<'a> From<&'a mut [u8; MAX * MAX]> for Place<'a> {
    fn from(data: &'a mut [u8; MAX * MAX]) -> Self {
        Self {
            data,
            at: 0,
            pitch: MAX,
        }
    }
}

/// What a prediction takes from there.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Part {
    /// The shifts right and down in quarter samples, 0 to 3, not both 0.
    pub(crate) fx: usize,
    pub(crate) fy: usize,
    /// The width and the height, [`MAX`] at most.
    pub(crate) size: (usize, usize),
    /// The rounding control value, 0 or 1.
    pub(crate) rnd: i16,
}

/// Predicts a block with the bicubic filter into `out`. The source has one sample before each row
/// and two after where the block is shifted right, and as many rows where it is shifted down.
#[inline]
pub(crate) fn bicubic(src: Source<'_>, part: Part, out: Place<'_>) {
    if part.size.0 < 8 {
        return mc::bicubic_twin(src, part, out);
    }
    either!(
        interpolation::bicubic(src, part, out),
        mc::bicubic_twin(src, part, out)
    )
}

/// Predicts a block with the bilinear filter into `out`. The source has a sample more after each
/// row where the block is shifted right, and a row more where it is shifted down.
#[inline]
pub(crate) fn bilinear(src: Source<'_>, part: Part, out: Place<'_>) {
    if part.size.0 < 8 {
        return mc::bilinear_twin(src, part, out);
    }
    either!(
        interpolation::bilinear(src, part, out),
        mc::bilinear_twin(src, part, out)
    )
}

/// [`bilinear`] of two blocks 8 or 4 samples wide with the same shifts, as a macroblock's colour
/// difference blocks are. Each source has a sample more after each row and a row more.
#[inline]
pub(crate) fn bilinear_pair(srcs: [Source<'_>; 2], part: Part, outs: [Place<'_>; 2]) {
    either!(interpolation::bilinear_pair(srcs, part, outs), {
        for (src, out) in srcs.into_iter().zip(outs) {
            mc::bilinear_twin(src, part, out);
        }
    })
}

/// Replaces the samples of a block of `size` at `to`, 16 or 8 wide, with their averages with
/// `from`'s, rounded up.
#[inline]
pub(crate) fn average(to: Place<'_>, from: Source<'_>, size: (usize, usize)) {
    either!(
        interpolation::average(to, from, size),
        mc::average_twin(to, from, size)
    )
}

/// Copies `h` rows of `W` samples from `src` to `out`; nothing where either hasn't room for them.
#[inline]
pub(crate) fn copy<const W: usize>(src: Source<'_>, h: usize, out: Place<'_>) {
    let from = Window::<&[u8], W>::over(src.data, src.at, src.stride, h);
    let to = Window::<_, W>::new(out.data, out.at, out.pitch, h);
    if let (Some(from), Some(mut to)) = (from, to) {
        for i in 0..h {
            from.fetch_ahead(i);
            to.put(i, 0, from.row(i));
        }
    }
}

/// The inverse transform of the `width` by `height` (each 4 or 8) coefficients at (`x`, `y`)
/// (each 0 or 4) of `block`, in place.
#[inline]
pub(crate) fn inverse(block: &mut Block, x: usize, y: usize, width: usize, height: usize) {
    either!(
        match (width, height) {
            (8, 8) => residue::inverse_8x8(block),
            (8, _) => residue::inverse_8x4(block, y),
            (_, 8) => residue::inverse_4x8(block, x),
            _ => residue::inverse_4x4(block, x, y),
        },
        transform::inverse(block, x, y, width, height)
    )
}

/// Writes `block` plus `bias`, held to 8 bits, at `at` of `plane`, lines `pitch` apart; nothing
/// where it doesn't fit.
#[inline]
pub(crate) fn put(plane: &mut [u8], at: usize, pitch: usize, block: &Block, bias: i16) {
    either!(
        residue::put(plane, at, pitch, block, bias),
        frame::put_block(plane, at, pitch, block, bias)
    )
}

/// Adds `block` to the samples at `at` of `plane`, held to 8 bits; nothing where it doesn't fit.
#[inline]
pub(crate) fn add(plane: &mut [u8], at: usize, pitch: usize, block: &Block) {
    either!(
        residue::add(plane, at, pitch, block),
        frame::add_block(plane, at, pitch, block)
    )
}

/// Filters along the level edge above the samples from `at` on, eight for each of `halves`,
/// whose bits 0 and 1 say which of its two segments are filtered. The lines across the edge are
/// `pitch` apart; `pq` is `PQUANT`.
#[inline]
pub(crate) fn level(plane: &mut [u8], at: usize, pitch: usize, pq: i16, halves: &[u8]) {
    either!(
        edges::level(plane, at, pitch, pq, halves),
        level_twin(plane, at, pitch, pq, halves)
    )
}

/// [`level`] a segment at a time.
pub(crate) fn level_twin(plane: &mut [u8], at: usize, pitch: usize, pq: i16, halves: &[u8]) {
    let wanted = |i: usize| halves.get(i / 2).is_some_and(|h| h >> (i & 1) & 1 == 1);
    deblock::edge_row(plane, at, pitch, halves.len() * 8, i32::from(pq), wanted);
}

/// Filters across upright edges `step` samples apart, 4 or 8, in turn, on eight lines `pitch`
/// apart, one edge for each of `masks`. Its bits 0 and 1 say which of the edge's two segments are
/// filtered: the first four lines and the last, or with `fields` the even and the odd ones. `at` is
/// the sample after the first edge on the first line.
#[inline]
pub(crate) fn uprights(
    plane: &mut [u8],
    at: usize,
    (step, pitch): (usize, usize),
    fields: bool,
    pq: i16,
    masks: &[u8],
) {
    either!(
        edges::uprights(plane, at, (step, pitch), fields, pq, masks),
        uprights_twin(plane, at, (step, pitch), fields, pq, masks)
    )
}

/// [`uprights`] a line at a time.
pub(crate) fn uprights_twin(
    plane: &mut [u8],
    at: usize,
    (step, pitch): (usize, usize),
    fields: bool,
    pq: i16,
    masks: &[u8],
) {
    // From one segment to the other, and from a segment's line to its next.
    let (other, line) = if fields {
        (pitch, 2 * pitch)
    } else {
        (4 * pitch, pitch)
    };
    for (i, mask) in masks.iter().enumerate() {
        for (segment, at) in [at, at + other].into_iter().enumerate() {
            if mask >> segment & 1 == 1 {
                deblock::edge_column(plane, at + i * step, line, i32::from(pq));
            }
        }
    }
}

#[cfg(test)]
mod tests;
