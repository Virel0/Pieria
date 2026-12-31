//! The vector kernels beside their twins in plain Rust, for the `vc1_twins` fuzz target to compare.
//! Not part of the crate's interface.
//!
//! Each function gives the planes or the block after the vector code, and after the twin.

use crate::simd::{self, Part, Place, Source};
use crate::{frame, mc, transform};

/// The width and height of the planes the kernels work on.
pub const SIDE: usize = 32;

/// A plane.
pub type Plane = [u8; SIDE * SIDE];

/// A block's coefficients or its residual.
pub type Block = [i16; 64];

/// The block at line 3 of `data`.
fn source(data: &Plane) -> Source<'_> {
    Source {
        data,
        at: 3 * SIDE + 3,
        stride: SIDE,
    }
}

/// The place of a block in `data`.
fn place(data: &mut Plane) -> Place<'_> {
    Place {
        data,
        at: SIDE + 5,
        pitch: SIDE,
    }
}

/// Predicts blocks from `from` over `to`, moved by a part of a sample `moved` says: as `kind` says
/// bicubic, bilinear, two at once, averaged or copied. They are 16 samples wide if `wide`, else 8 (two
/// at once half as wide), and 16 lines or 8 high.
pub fn predict(
    kind: u8,
    from: &[Plane; 2],
    to: &[Plane; 2],
    moved: u8,
    [wide, high]: [bool; 2],
) -> [[Plane; 2]; 2] {
    let of = |long| if long { 16 } else { 8 };
    let size = (of(wide), of(high));
    let part = |size| Part {
        // From one quarter across to three both ways.
        fx: usize::from((moved % 15 + 1) & 3),
        fy: usize::from((moved % 15 + 1) >> 2),
        size,
        rnd: i16::from(moved >> 7),
    };
    let (mut vector, mut twin) = (*to, *to);
    let ([a, b], [c, d]) = (&mut vector, &mut twin);
    let src = source(&from[0]);
    match kind % 5 {
        0 => {
            simd::bicubic(src, part(size), place(a));
            mc::bicubic_twin(src, part(size), place(c));
        }
        1 => {
            simd::bilinear(src, part(size), place(a));
            mc::bilinear_twin(src, part(size), place(c));
        }
        2 => {
            let part = part((size.0 / 2, size.1 / 2));
            let srcs = [src, source(&from[1])];
            simd::bilinear_pair(srcs, part, [place(a), place(b)]);
            mc::bilinear_twin(srcs[0], part, place(c));
            mc::bilinear_twin(srcs[1], part, place(d));
        }
        3 => {
            simd::average(place(a), src, size);
            mc::average_twin(place(c), src, size);
        }
        _ => {
            if size.0 == 16 {
                simd::copy::<16>(src, size.1, place(a));
            } else {
                simd::copy::<8>(src, size.1, place(a));
            }
            let still = Part {
                fx: 0,
                fy: 0,
                size,
                rnd: 0,
            };
            mc::bilinear_twin(src, still, place(c));
        }
    }
    [vector, twin]
}

/// Transforms the subblock of `block` that `kind` picks, of any of the four sizes.
pub fn inverse(block: &Block, kind: u8) -> [Block; 2] {
    let (width, height) = match kind % 4 {
        0 => (8, 8),
        1 => (8, 4),
        2 => (4, 8),
        _ => (4, 4),
    };
    let x = if width == 4 && kind & 4 != 0 { 4 } else { 0 };
    let y = if height == 4 && kind & 8 != 0 { 4 } else { 0 };
    let (mut vector, mut twin) = (*block, *block);
    simd::inverse(&mut vector, x, y, width, height);
    transform::inverse(&mut twin, x, y, width, height);
    [vector, twin]
}

/// Adds `block` to the samples of `plane`, or puts it there with `bias` added.
pub fn residue(plane: &Plane, block: &Block, bias: Option<i16>) -> [Plane; 2] {
    let (at, pitch) = (SIDE + 5, SIDE);
    let (mut vector, mut twin) = (*plane, *plane);
    if let Some(bias) = bias {
        simd::put(&mut vector, at, pitch, block, bias);
        frame::put_block(&mut twin, at, pitch, block, bias);
    } else {
        simd::add(&mut vector, at, pitch, block);
        frame::add_block(&mut twin, at, pitch, block);
    }
    [vector, twin]
}

/// Filters the edges `masks` names in a plane, with the quantizer `pq`: level ones, or as `kind`
/// says upright ones four or eight samples apart, their segments by fields or not.
pub fn edges(plane: &Plane, kind: u8, pq: u8, masks: [u8; 3]) -> [Plane; 2] {
    let masks = masks.map(|m| m & 3);
    let pq = i16::from(pq % 31 + 1);
    let (mut vector, mut twin) = (*plane, *plane);
    if kind & 1 == 0 {
        // Every line, or every other.
        let pitch = if kind & 2 == 0 { SIDE } else { 2 * SIDE };
        let at = 9 * SIDE + 4;
        simd::level(&mut vector, at, pitch, pq, &masks);
        simd::level_twin(&mut twin, at, pitch, pq, &masks);
    } else {
        let step = if kind & 2 == 0 { 4 } else { 8 };
        let (at, fields) = (3 * SIDE + 4, kind & 4 != 0);
        simd::uprights(&mut vector, at, (step, SIDE), fields, pq, &masks);
        simd::uprights_twin(&mut twin, at, (step, SIDE), fields, pq, &masks);
    }
    [vector, twin]
}
