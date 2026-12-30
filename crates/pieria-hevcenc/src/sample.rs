//! A sample of a picture: a byte at 8 bits, two at 10.

use std::fmt::Debug;

use crate::pixels::{Lines, apart_twin};
use crate::sao::{offset_twin, sorted_twin};
use crate::simd::{self, Level};

/// What samples are kept as.
pub(crate) trait Sample:
    Copy + Default + Debug + Eq + Send + Sync + Into<i32> + Into<u32> + 'static
{
    /// The bytes one takes.
    const BYTES: usize;
    /// `value`, which is within the samples' range.
    fn of(value: i32) -> Self;
    /// The sample read from the first [`Sample::BYTES`] of `bytes`, low byte first, the value
    /// in the high bits of `depth` (as NV12 and P010 hold it).
    fn read(bytes: &[u8], depth: u32) -> Self;
    /// Adds the sample to `out` as [`Sample::read`] takes it.
    fn write(self, depth: u32, out: &mut Vec<u8>);
    /// The sum of the absolute differences of two lines, as long as the shorter.
    fn apart(at: Level, a: &[Self], b: &[Self]) -> u32;
    /// [`crate::pixels::sad_twin`]: the sum of the absolute differences of two blocks, or any past `most`.
    fn sad(at: Level, a: Lines<'_, Self>, b: Lines<'_, Self>, size: [usize; 2], most: u64) -> u32;
    /// [`crate::pixels::left_twin`]: what the mean of two predictions leaves, after a Hadamard
    /// transform.
    fn left(at: Level, source: Lines<'_, Self>, means: [Lines<'_, u16>; 2], n: usize) -> [u32; 2];
    /// The samples of the 8x8 `block` added up at 8 bits, of `depth` as they are, and their squares.
    fn spread(at: Level, block: Lines<'_, Self>, depth: u32) -> [u32; 2];
    /// [`crate::pixels::squares_twin`]: the sum of squared differences of two blocks.
    fn squares(at: Level, from: Lines<'_, Self>, other: Lines<'_, u16>, n: usize) -> u64;
    /// [`sorted_twin`]: a line's samples in each category of the sample adaptive offset.
    fn sorted(at: Level, source: &[Self], line: &[Self], sides: [&[Self]; 2]) -> [[i32; 2]; 4];
    /// [`offset_twin`]: a line with the categories' offsets.
    fn offset(
        at: Level,
        line: &[Self],
        sides: [&[Self]; 2],
        by: [i8; 4],
        depth: u32,
        out: &mut [Self],
    );
    /// [`crate::inter::across_twin`], for samples of the type's bits: 8 or 10.
    fn across(lines: &[&[Self]], taps: &[i32; 8], width: usize, out: &mut [i16]);
    /// [`crate::inter::down_twin`], likewise.
    fn down(lines: &[&[Self]], taps: &[i32; 8], width: usize, out: &mut [i16]);
}

impl Sample for u8 {
    const BYTES: usize = 1;

    #[inline(always)]
    fn of(value: i32) -> Self {
        value as u8
    }

    #[inline(always)]
    fn read(bytes: &[u8], _depth: u32) -> Self {
        bytes.first().copied().unwrap_or(0)
    }

    #[inline(always)]
    fn write(self, _depth: u32, out: &mut Vec<u8>) {
        out.push(self);
    }

    #[inline(always)]
    fn apart(at: Level, a: &[Self], b: &[Self]) -> u32 {
        simd::apart(at, a, b)
    }

    #[inline(always)]
    fn sad(at: Level, a: Lines<'_, Self>, b: Lines<'_, Self>, size: [usize; 2], most: u64) -> u32 {
        simd::sad(at, a, b, size, most)
    }

    #[inline(always)]
    fn left(at: Level, source: Lines<'_, Self>, means: [Lines<'_, u16>; 2], n: usize) -> [u32; 2] {
        simd::left_bytes(at, source, means, n)
    }

    #[inline(always)]
    fn spread(at: Level, block: Lines<'_, Self>, _depth: u32) -> [u32; 2] {
        simd::spread8(at, block)
    }

    #[inline(always)]
    fn squares(at: Level, from: Lines<'_, Self>, other: Lines<'_, u16>, n: usize) -> u64 {
        simd::squares(at, from, other, n)
    }

    #[inline(always)]
    fn sorted(at: Level, source: &[Self], line: &[Self], sides: [&[Self]; 2]) -> [[i32; 2]; 4] {
        simd::sorted(at, source, line, sides)
    }

    #[inline(always)]
    fn offset(
        at: Level,
        line: &[Self],
        sides: [&[Self]; 2],
        by: [i8; 4],
        _depth: u32,
        out: &mut [Self],
    ) {
        simd::offset(at, line, sides, by, out);
    }

    #[inline(always)]
    fn across(lines: &[&[Self]], taps: &[i32; 8], width: usize, out: &mut [i16]) {
        simd::across(simd::level(), lines, taps, width, out);
    }

    #[inline(always)]
    fn down(lines: &[&[Self]], taps: &[i32; 8], width: usize, out: &mut [i16]) {
        simd::down(simd::level(), lines, taps, width, out);
    }
}

impl Sample for u16 {
    const BYTES: usize = 2;

    #[inline(always)]
    fn of(value: i32) -> Self {
        value as u16
    }

    #[inline(always)]
    fn read(bytes: &[u8], depth: u32) -> Self {
        match bytes {
            [low, high, ..] => u16::from_le_bytes([*low, *high]) >> (16 - depth),
            _ => 0,
        }
    }

    #[inline(always)]
    fn write(self, depth: u32, out: &mut Vec<u8>) {
        out.extend_from_slice(&(self << (16 - depth)).to_le_bytes());
    }

    #[inline(always)]
    fn apart(_at: Level, a: &[Self], b: &[Self]) -> u32 {
        apart_twin(a, b)
    }

    #[inline(always)]
    fn sad(at: Level, a: Lines<'_, Self>, b: Lines<'_, Self>, size: [usize; 2], most: u64) -> u32 {
        simd::sad_deep(at, a, b, size, most)
    }

    #[inline(always)]
    fn left(at: Level, source: Lines<'_, Self>, means: [Lines<'_, u16>; 2], n: usize) -> [u32; 2] {
        simd::left_words(at, source, means, n)
    }

    #[inline(always)]
    fn spread(at: Level, block: Lines<'_, Self>, depth: u32) -> [u32; 2] {
        let mut eight = [[0; 8]; 8];
        for (to, from) in eight.iter_mut().zip(block.iter()) {
            for (to, &from) in to.iter_mut().zip(from) {
                *to = (from >> (depth - 8)) as u8;
            }
        }
        simd::spread8(at, Lines::from(eight.as_flattened(), 8, [0; 2]))
    }

    #[inline(always)]
    fn squares(at: Level, from: Lines<'_, Self>, other: Lines<'_, u16>, n: usize) -> u64 {
        simd::squares_deep(at, from, other, n)
    }

    #[inline(always)]
    fn sorted(_at: Level, source: &[Self], line: &[Self], sides: [&[Self]; 2]) -> [[i32; 2]; 4] {
        sorted_twin(source, line, sides)
    }

    #[inline(always)]
    fn offset(
        _at: Level,
        line: &[Self],
        sides: [&[Self]; 2],
        by: [i8; 4],
        depth: u32,
        out: &mut [Self],
    ) {
        offset_twin(line, sides, by, depth, out);
    }

    #[inline(always)]
    fn across(lines: &[&[Self]], taps: &[i32; 8], width: usize, out: &mut [i16]) {
        simd::across_deep(simd::level(), lines, taps, width, out);
    }

    #[inline(always)]
    fn down(lines: &[&[Self]], taps: &[i32; 8], width: usize, out: &mut [i16]) {
        simd::down_deep(simd::level(), lines, taps, width, out);
    }
}
