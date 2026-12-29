//! The loops that vector instructions take over (`docs/decisions/simd.md`): interpolation, the
//! inverse transform and the loop filter, each beside its twin in plain Rust. The kernels are written
//! once ([`interpolation`], [`residue`], [`edges`]) over the few instructions a file for each
//! architecture names.

#[cfg(target_arch = "aarch64")]
mod aarch64;
#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
mod edges;
#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
mod interpolation;
#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
mod residue;
#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
mod window;
#[cfg(target_arch = "x86_64")]
mod x86;

#[cfg(target_arch = "aarch64")]
use aarch64 as ops;
#[cfg(target_arch = "x86_64")]
use x86 as ops;

use crate::loopfilter::{self, Limits};
use crate::transform;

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

/// The most lines an interpolation reads.
const MOST_LINES: usize = 16 + 5;

/// How many samples from its first the source of a block of `width` must have in each line, for the
/// kernels read eight at once at least.
pub(crate) fn read(width: usize) -> usize {
    width.max(8)
}

/// A block to interpolate: its samples come from `src`, lines `stride` apart, the first of them at
/// `at`; and go to `to`. Its width is 4, 8 or 16.
#[derive(Debug)]
pub(crate) struct Block<'a> {
    pub(crate) src: &'a [u8],
    pub(crate) at: usize,
    pub(crate) stride: usize,
    /// The filters' weights, across and down.
    pub(crate) across: &'a [i16; 6],
    pub(crate) down: &'a [i16; 6],
    pub(crate) to: &'a mut [u8],
    pub(crate) to_at: usize,
    pub(crate) to_stride: usize,
    pub(crate) size: [usize; 2],
}

/// Interpolates a block, across and down where `ways` says so. Wherever it goes across, the source has
/// two samples before each line of the block and three after it; where down, as many lines; and each
/// line has the samples [`read`] says.
pub(crate) fn interpolate(block: Block<'_>, ways: [bool; 2]) {
    either!(
        interpolation::interpolate(block, ways),
        interpolate_twin(block, ways)
    )
}

/// [`interpolate`] for two blocks of one size, at most 8 samples wide, and by the same filters.
pub(crate) fn interpolate_two(blocks: [Block<'_>; 2], ways: [bool; 2]) {
    either!(interpolation::interpolate_two(blocks, ways), {
        for block in blocks {
            interpolate_twin(block, ways);
        }
    })
}

/// A sample between those of `six`.
fn between(six: impl Iterator<Item = u8>, taps: &[i16; 6]) -> u8 {
    let sum: i32 = six
        .zip(taps)
        .map(|(s, &t)| i32::from(s) * i32::from(t))
        .sum();
    ((sum + 64) >> 7).clamp(0, 255) as u8
}

/// [`interpolate`] as the specification words it.
pub(crate) fn interpolate_twin(block: Block<'_>, [across, down]: [bool; 2]) {
    let [w, h] = block.size;
    let get = |of: &[u8], at: usize| of.get(at).copied().unwrap_or(0);
    // Two lines before the block's and three after it, for the filter down.
    let (over, lines) = if down { (2, h + 5) } else { (0, h) };
    let mut rows = [[0; 16]; MOST_LINES];
    for (y, row) in rows.iter_mut().enumerate().take(lines) {
        let line = (block.at + y * block.stride).wrapping_sub(over * block.stride);
        for (x, to) in row.iter_mut().enumerate().take(w) {
            let at = line.wrapping_add(x);
            *to = if across {
                between(
                    (0..6).map(|i| get(block.src, (at + i).wrapping_sub(2))),
                    block.across,
                )
            } else {
                get(block.src, at)
            };
        }
    }
    for y in 0..h {
        let from = block.to_at + y * block.to_stride;
        let line = block.to.get_mut(from..from + w).unwrap_or_default();
        for (x, to) in line.iter_mut().enumerate() {
            let column = rows.iter().skip(y).map(|row| get(row, x));
            *to = if down {
                between(column.take(6), block.down)
            } else {
                rows.get(y).map_or(0, |row| get(row, x))
            };
        }
    }
}

/// Adds the inverse transforms of two blocks to the samples of `plane` from `at` on, one beside the
/// other.
pub(crate) fn add_two(blocks: &[[i16; 16]; 2], plane: &mut [u8], at: usize, stride: usize) {
    either!(
        residue::add_two(blocks, plane, at, stride),
        add_two_twin(blocks, plane, at, stride)
    )
}

pub(crate) fn add_two_twin(blocks: &[[i16; 16]; 2], plane: &mut [u8], at: usize, stride: usize) {
    let [a, b] = blocks;
    transform::add(a, plane, at, stride);
    transform::add(b, plane, at + 4, stride);
}

/// The same for one block.
pub(crate) fn add_one(block: &[i16; 16], plane: &mut [u8], at: usize, stride: usize) {
    either!(
        residue::add_one(block, plane, at, stride),
        transform::add(block, plane, at, stride)
    )
}

/// Adds the inverse transforms of four blocks side by side of whose coefficients only the first,
/// `firsts`, aren't 0.
pub(crate) fn add_firsts_4(firsts: &[i16; 4], plane: &mut [u8], at: usize, stride: usize) {
    either!(
        residue::add_firsts_4(firsts, plane, at, stride),
        transform::add_firsts(firsts, plane, at, stride)
    )
}

/// The same for two blocks.
pub(crate) fn add_firsts_2(firsts: &[i16; 2], plane: &mut [u8], at: usize, stride: usize) {
    either!(
        residue::add_firsts_2(firsts, plane, at, stride),
        transform::add_firsts(firsts, plane, at, stride)
    )
}

/// What an edge is filtered by.
#[derive(Debug, Clone, Copy)]
pub(crate) struct EdgeLimits {
    /// Whether the edge is between macroblocks.
    pub(crate) between_mbs: bool,
    /// The most the samples at the edge may differ: 193 at most, from the largest level. The kernels
    /// need it below 255, where their sums stop.
    pub(crate) limit: u8,
    pub(crate) interior: u8,
    pub(crate) variance: u8,
}

impl EdgeLimits {
    pub(crate) fn new(k: &Limits, between_mbs: bool) -> Self {
        Self {
            between_mbs,
            limit: if between_mbs { k.outer } else { k.inner },
            interior: k.interior,
            variance: k.variance,
        }
    }
}

/// The normal filter along the level edge of the luma above the 16 samples of `plane` from `at` on.
pub(crate) fn level_16(plane: &mut [u8], at: usize, stride: usize, k: &EdgeLimits) {
    either!(
        edges::level_16(plane, at, stride, k),
        loopfilter::edge(plane, at, (stride, 1), 16, k)
    )
}

/// The same for the 8 samples of each of the planes of chroma.
pub(crate) fn level_8([u, v]: [&mut [u8]; 2], at: usize, stride: usize, k: &EdgeLimits) {
    either!(edges::level_8([u, v], at, stride, k), {
        loopfilter::edge(u, at, (stride, 1), 8, k);
        loopfilter::edge(v, at, (stride, 1), 8, k);
    })
}

/// The normal filter along the upright edge of the luma left of the 16 samples down from `at`.
pub(crate) fn upright_16(plane: &mut [u8], at: usize, stride: usize, k: &EdgeLimits) {
    either!(
        {
            let (parts, ats) = halves(plane, at, stride);
            edges::upright(parts, ats, stride, k)
        },
        loopfilter::edge(plane, at, (1, stride), 16, k)
    )
}

/// The same for the 8 samples of each of the planes of chroma.
pub(crate) fn upright_8([u, v]: [&mut [u8]; 2], at: usize, stride: usize, k: &EdgeLimits) {
    either!(edges::upright([u, v], [at; 2], stride, k), {
        loopfilter::edge(u, at, (1, stride), 8, k);
        loopfilter::edge(v, at, (1, stride), 8, k);
    })
}

/// The simple filter along a level edge, as [`level_16`].
pub(crate) fn simple_level(plane: &mut [u8], at: usize, stride: usize, limit: u8) {
    either!(
        edges::simple_level(plane, at, stride, limit),
        loopfilter::simple_edge(plane, at, (stride, 1), limit)
    )
}

/// The simple filter along an upright edge, as [`upright_16`].
pub(crate) fn simple_upright(plane: &mut [u8], at: usize, stride: usize, limit: u8) {
    either!(
        {
            let (parts, ats) = halves(plane, at, stride);
            edges::simple_upright(parts, ats, stride, limit)
        },
        loopfilter::simple_edge(plane, at, (1, stride), limit)
    )
}

/// The first eight of the sixteen lines around an upright edge at `at`, and the others, each with where
/// the edge is in it.
#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
#[inline(always)]
fn halves(plane: &mut [u8], at: usize, stride: usize) -> ([&mut [u8]; 2], [usize; 2]) {
    let middle = (at + 8 * stride).saturating_sub(4).min(plane.len());
    let (first, second) = plane.split_at_mut(middle);
    ([first, second], [at, 4])
}

#[cfg(test)]
mod tests;
