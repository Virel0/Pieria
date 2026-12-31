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

/// What the mean of the predictions `a` and `b`, lines of `stride`, leaves of the block of `n`
/// samples of 8 bits that `source` starts with, lines of `n`: the sum of the magnitudes of the
/// Hadamard transforms of its blocks of 8x8, and the largest of those.
pub fn left(at: Set, source: &[u8], [a, b]: [&[u16]; 2], stride: usize, n: usize) -> [u32; 2] {
    let means = [a, b].map(|v| pixels::Lines { data: v, stride });
    let source = pixels::Lines {
        data: source,
        stride: n,
    };
    simd::left_bytes(at.0, source, means, n)
}

/// The same of samples of up to 10 bits.
pub fn left_deep(
    at: Set,
    source: &[u16],
    [a, b]: [&[u16]; 2],
    stride: usize,
    n: usize,
) -> [u32; 2] {
    let means = [a, b].map(|v| pixels::Lines { data: v, stride });
    let source = pixels::Lines {
        data: source,
        stride: n,
    };
    simd::left_words(at.0, source, means, n)
}

/// The sum of the absolute differences of two blocks `n` across and `high` down, in lines of
/// `strides`, or any sum past `most`.
pub fn sad_block(
    at: Set,
    [a, b]: [&[u8]; 2],
    strides: [usize; 2],
    size: [usize; 2],
    most: u64,
) -> u32 {
    let a = pixels::Lines {
        data: a,
        stride: strides[0],
    };
    let b = pixels::Lines {
        data: b,
        stride: strides[1],
    };
    simd::sad(at.0, a, b, size, most)
}

/// The same of samples of up to 10 bits.
pub fn sad_deep(
    at: Set,
    [a, b]: [&[u16]; 2],
    strides: [usize; 2],
    size: [usize; 2],
    most: u64,
) -> u32 {
    let a = pixels::Lines {
        data: a,
        stride: strides[0],
    };
    let b = pixels::Lines {
        data: b,
        stride: strides[1],
    };
    simd::sad_deep(at.0, a, b, size, most)
}

/// What the look ahead asks of the blocks of 8x8 bytes that `a` and `b` start with, in lines of
/// `strides`: their absolute differences, their squared ones, those of `a` to the places half a
/// sample from the middle of the 10x10 that `b` starts with, and `a`'s sums.
pub fn looked(at: Set, [a, b]: [&[u8]; 2], strides: [usize; 2]) -> (u32, u32, [u32; 8], [u32; 2]) {
    let a = pixels::Lines {
        data: a,
        stride: strides[0],
    };
    let b = pixels::Lines {
        data: b,
        stride: strides[1],
    };
    let (sum, squares) = (simd::sad8(at.0, a, b), simd::squares8(at.0, a, b));
    (
        sum,
        squares,
        simd::near8(at.0, a, b),
        simd::spread8(at.0, a),
    )
}

/// How many samples of `line`, up to 64, there are in each category of the sample adaptive
/// offset, and how much `source` is above them, given their neighbours on two sides.
pub fn sorted(at: Set, source: &[u8], line: &[u8], sides: [&[u8]; 2]) -> [[i32; 2]; 4] {
    simd::sorted(at.0, source, line, sides)
}

/// The samples of `line`, up to 64, with their categories' offsets.
pub fn offset(at: Set, line: &[u8], sides: [&[u8]; 2], by: [i8; 4], out: &mut [u8]) {
    simd::offset(at.0, line, sides, by, out);
}

/// The sum of squared differences of two blocks of `n` samples of 8 bits, in lines of `n`.
pub fn squares(at: Set, from: &[u8], other: &[u16], n: usize) -> u64 {
    let other = pixels::Lines {
        data: other,
        stride: n,
    };
    let from = pixels::Lines {
        data: from,
        stride: n,
    };
    simd::squares(at.0, from, other, n)
}

/// The same of samples of up to 10 bits.
pub fn squares_deep(at: Set, from: &[u16], other: &[u16], n: usize) -> u64 {
    let [from, other] = [from, other].map(|v| pixels::Lines { data: v, stride: n });
    simd::squares_deep(at.0, from, other, n)
}

/// A sub-block's levels in the order of scan `scan`, and a bit for each that isn't zero.
pub fn gathered(at: Set, lines: [&[i16; 4]; 4], scan: usize) -> ([i16; 16], u32) {
    simd::gathered(at.0, lines, scan)
}

/// Lines for columns of a block of `n` lines of `n`.
pub fn turn(at: Set, n: usize, block: &mut [u16]) {
    simd::turn(at.0, n, block);
}

/// The forward transform with the instructions of `at`.
pub fn forward_at(at: Set, n: usize, block: &mut [i16], scratch: &mut [i16]) {
    simd::forward(at.0, n, 8, block, scratch);
}

/// The levels of a residual `n` across of samples of `depth` bits, by a coefficient's `scale`
/// under 2^15, what is `add`ed to that product and the `bits` it is shifted down by, and whether
/// there are any.
pub fn levels(
    at: Set,
    (n, depth): (usize, u32),
    [scale, add, bits]: [u32; 3],
    block: &mut [i16],
    scratch: &mut [i16],
) -> bool {
    let step = transform::Step {
        scale,
        add,
        bits,
        kept: None,
    };
    simd::levels(at.0, (n, depth), &step, block, scratch)
}

/// The coefficients of a residual `n` across of samples of `depth` bits, those under `least`
/// zeros, and whether there are any others.
pub fn coefficients(
    at: Set,
    (n, depth): (usize, u32),
    least: u32,
    block: &mut [i16],
    scratch: &mut [i16],
) -> bool {
    let step = transform::Step {
        scale: 1,
        add: 0,
        bits: 0,
        kept: Some(least),
    };
    simd::levels(at.0, (n, depth), &step, block, scratch)
}

/// Levels scaled back to coefficients: times `by`, and shifted `down`, rounded, or `up`,
/// the other being 0.
pub fn scale(at: Set, (by, down, up): (i32, u32, u32), block: &mut [i16]) {
    simd::scale(at.0, &transform::Scale { by, down, up }, block);
}

/// The inverse transform of coefficients `n` across to a residual of `depth` bits.
pub fn inverse_at(at: Set, (n, depth): (usize, u32), block: &mut [i16], scratch: &mut [i16]) {
    simd::inverse(at.0, n, depth, block, scratch);
}

/// A block of lines of samples through an interpolation filter across, each line of `out`
/// `width` numbers.
pub fn across_block(at: Set, lines: &[&[u8]], taps: &[i32; 8], width: usize, out: &mut [i16]) {
    simd::across(at.0, lines, taps, width, out);
}

/// The same of samples of 10 bits.
pub fn across_deep(at: Set, lines: &[&[u16]], taps: &[i32; 8], width: usize, out: &mut [i16]) {
    simd::across_deep(at.0, lines, taps, width, out);
}

/// Those down.
pub fn down_deep(at: Set, lines: &[&[u16]], taps: &[i32; 8], width: usize, out: &mut [i16]) {
    simd::down_deep(at.0, lines, taps, width, out);
}

/// Bytes down, a line from each eight of `lines`.
pub fn down_block(at: Set, lines: &[&[u8]], taps: &[i32; 8], width: usize, out: &mut [i16]) {
    simd::down(at.0, lines, taps, width, out);
}

/// The same down of what [`across_block`] left in `from`.
pub fn down_again(at: Set, from: &[i16], taps: &[i32; 8], width: usize, out: &mut [i16]) {
    simd::down_again(at.0, from, taps, width, out);
}
