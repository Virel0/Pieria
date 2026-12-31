//! What the look ahead asks of blocks of 8x8 bytes, in plain Rust: the twins of the vector code
//! in `simd/x86/look.rs`.

use super::BLOCK;
use crate::pixels::Lines;

/// The samples of a block.
#[inline(always)]
pub(super) fn eight(block: Lines<'_, u8>) -> [[u8; BLOCK]; BLOCK] {
    let mut out = [[0; BLOCK]; BLOCK];
    for (to, from) in out.iter_mut().zip(block.iter()) {
        if let Some(from) = from.first_chunk() {
            *to = *from;
        }
    }
    out
}

/// The absolute differences of two blocks of 8x8.
#[inline(always)]
pub(crate) fn sad_twin(a: Lines<'_, u8>, b: Lines<'_, u8>) -> u32 {
    let (a, b) = (eight(a), eight(b));
    let both = a.as_flattened().iter().zip(b.as_flattened());
    both.map(|(&a, &b)| u32::from(a.abs_diff(b))).sum()
}

/// The squares of the differences of two blocks.
#[inline(always)]
fn apart(a: &[[u8; BLOCK]; BLOCK], b: &[[u8; BLOCK]; BLOCK]) -> u32 {
    let mut sum = 0;
    for (a, b) in a.iter().zip(b) {
        for (&a, &b) in a.iter().zip(b) {
            let d = i16::from(a) - i16::from(b);
            sum += i32::from(d) * i32::from(d);
        }
    }
    sum as u32
}

/// [`apart`] of two blocks where they lie.
#[inline(always)]
pub(crate) fn squares_twin(a: Lines<'_, u8>, b: Lines<'_, u8>) -> u32 {
    apart(&eight(a), &eight(b))
}

/// The samples of a block of 8x8 added up, and their squares.
#[inline(always)]
pub(crate) fn spread_twin(block: Lines<'_, u8>) -> [u32; 2] {
    let block = eight(block);
    let all = block.as_flattened().iter().map(|&v| u32::from(v));
    [all.clone().sum(), all.map(|v| v * v).sum()]
}

/// The squares of the differences of the 8x8 `block` and what lies half a sample from the middle
/// of the 10x10 samples `around`: above, to the left, to the right and below, then the corners.
#[inline(always)]
pub(crate) fn near_twin(block: Lines<'_, u8>, around: Lines<'_, u8>) -> [u32; 8] {
    let mut near = [[0u8; BLOCK + 2]; BLOCK + 2];
    for (to, from) in near.iter_mut().zip(around.iter()) {
        if let Some(from) = from.first_chunk() {
            *to = *from;
        }
    }
    let block = eight(block);
    PLACES.map(|[dx, dy]| {
        let first = |d: i16| if d < 0 { 0 } else { 1 };
        let (ax, bx) = (first(dx), first(dx) + usize::from(dx != 0));
        let (ay, by) = (first(dy), first(dy) + usize::from(dy != 0));
        between(&block, &near, [ax, bx], [ay, by])
    })
}

/// Where those are.
pub(super) const PLACES: [[i16; 2]; 8] = [
    [0, -1],
    [-1, 0],
    [1, 0],
    [0, 1],
    [-1, -1],
    [1, -1],
    [-1, 1],
    [1, 1],
];

/// The squares of the differences of `block` and the means of four samples of `near`: those
/// from two columns and two lines on, which may be the same.
#[inline(always)]
fn between(
    block: &[[u8; BLOCK]; BLOCK],
    near: &[[u8; BLOCK + 2]; BLOCK + 2],
    [ax, bx]: [usize; 2],
    [ay, by]: [usize; 2],
) -> u32 {
    let part = |y: usize, x: usize| -> [u8; BLOCK] {
        let part = near.get(y).and_then(|line| line.get(x..)?.first_chunk());
        part.copied().unwrap_or_default()
    };
    let mut sum = 0;
    for (y, line) in block.iter().enumerate() {
        let four = [
            part(ay + y, ax),
            part(ay + y, bx),
            part(by + y, ax),
            part(by + y, bx),
        ];
        let [a, b, c, d] = four.map(|part| part.map(u16::from));
        let means: [u16; BLOCK] = std::array::from_fn(|n| {
            let at = |line: &[u16; BLOCK]| line.get(n).copied().unwrap_or(0);
            (at(&a) + at(&b) + at(&c) + at(&d) + 2) >> 2
        });
        for (&v, &mean) in line.iter().zip(&means) {
            let d = i16::from(v) - mean as i16;
            sum += i32::from(d) * i32::from(d);
        }
    }
    sum as u32
}
