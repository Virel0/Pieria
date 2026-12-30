//! The vector kernels beside their twins in plain Rust, for the `vp8_twins` fuzz target to compare.
//! Not part of the crate's interface.
//!
//! Each function gives the plane after the vector code, and after the twin.

use crate::loopfilter;
use crate::simd::{self, Block, EdgeLimits};
use crate::tables::{SIX_TAPS, TWO_TAPS};
use crate::transform;

/// The width and height of the planes the kernels work on.
pub const SIDE: usize = 32;

/// A plane.
pub type Plane = [u8; SIDE * SIDE];

/// Interpolates a block of `size` from each of `srcs`, moved by `part` eighths, into an even plane, one
/// below the other: together where they are at most 8 samples wide.
pub fn interpolate(srcs: &[Plane; 2], two: bool, part: [u8; 2], size: [usize; 2]) -> [Vec<u8>; 2] {
    let taps = if two { &TWO_TAPS } else { &SIX_TAPS };
    let ways = part.map(|part| part % 8 != 0);
    let [across, down] = part.map(|part| taps.get(usize::from(part % 8)).unwrap_or(&[0; 6]));
    [true, false].map(|vector| {
        let mut both = vec![0; 2 * SIDE * SIDE];
        let (a, b) = both.split_at_mut(SIDE * SIDE);
        let block = |src, to| Block {
            src,
            at: 2 * SIDE + 2,
            stride: SIDE,
            across,
            down,
            to,
            to_at: 1,
            to_stride: SIDE,
            size,
        };
        let [first, second] = [block(&srcs[0], a), block(&srcs[1], b)];
        if !vector {
            simd::interpolate_twin(first, ways);
            simd::interpolate_twin(second, ways);
        } else if size[0] > 8 {
            simd::interpolate(first, ways);
            simd::interpolate(second, ways);
        } else {
            simd::interpolate_two([first, second], ways);
        }
        both
    })
}

/// Adds residue to the plane: of two blocks, of the first, of four blocks' first coefficients, and of
/// two blocks', as `kind` says.
pub fn add(plane: &Plane, blocks: &[[i16; 16]; 2], kind: u8) -> [Plane; 2] {
    let (at, stride) = (SIDE + 3, SIDE);
    let (mut vector, mut twin) = (*plane, *plane);
    let [first, _] = blocks;
    let [a, b, c, d, ..] = *first;
    match kind % 4 {
        0 => {
            simd::add_two(blocks, &mut vector, at, stride);
            simd::add_two_twin(blocks, &mut twin, at, stride);
        }
        1 => {
            simd::add_one(first, &mut vector, at, stride);
            transform::add(first, &mut twin, at, stride);
        }
        2 => {
            simd::add_firsts_4(&[a, b, c, d], &mut vector, at, stride);
            transform::add_firsts(&[a, b, c, d], &mut twin, at, stride);
        }
        _ => {
            simd::add_firsts_2(&[a, b], &mut vector, at, stride);
            transform::add_firsts(&[a, b], &mut twin, at, stride);
        }
    }
    [vector, twin]
}

/// Filters an edge of the plane, or of two, as `kind` says: the limits are those at the edge, inside
/// and of the variance.
pub fn edge(
    planes: &[Plane; 2],
    kind: u8,
    between_mbs: bool,
    [limit, interior, variance]: [u8; 3],
) -> [[Plane; 2]; 2] {
    let k = &EdgeLimits {
        between_mbs,
        limit,
        interior,
        variance,
    };
    let (at, stride) = (6 * SIDE + 7, SIDE);
    let (level, upright) = ((stride, 1), (1, stride));
    let (mut vector, mut twin) = (*planes, *planes);
    let ([a, b], [c, d]) = (&mut vector, &mut twin);
    match kind % 6 {
        0 => {
            simd::level_16(a, at, stride, k);
            loopfilter::edge(c, at, level, 16, k);
        }
        1 => {
            simd::upright_16(a, at, stride, k);
            loopfilter::edge(c, at, upright, 16, k);
        }
        2 => {
            simd::level_8([a, b], at, stride, k);
            loopfilter::edge(c, at, level, 8, k);
            loopfilter::edge(d, at, level, 8, k);
        }
        3 => {
            simd::upright_8([a, b], at, stride, k);
            loopfilter::edge(c, at, upright, 8, k);
            loopfilter::edge(d, at, upright, 8, k);
        }
        4 => {
            simd::simple_level(a, at, stride, limit);
            loopfilter::simple_edge(c, at, level, limit);
        }
        _ => {
            simd::simple_upright(a, at, stride, limit);
            loopfilter::simple_edge(c, at, upright, limit);
        }
    }
    [vector, twin]
}
