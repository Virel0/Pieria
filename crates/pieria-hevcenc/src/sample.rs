//! A sample of a picture: a byte at 8 bits, two at 10.

use std::fmt::Debug;

use crate::inter::{across_twin, down_twin};
use crate::pixels::apart_twin;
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
    /// [`across_twin`], for samples of `shift` bits more than 8.
    fn across(lines: &[&[Self]], taps: &[i32; 8], shift: u32, width: usize, out: &mut [i16]);
    /// [`down_twin`], likewise.
    fn down(lines: &[&[Self]], taps: &[i32; 8], shift: u32, width: usize, out: &mut [i16]);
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
    fn across(lines: &[&[Self]], taps: &[i32; 8], _shift: u32, width: usize, out: &mut [i16]) {
        simd::across(simd::level(), lines, taps, width, out);
    }

    #[inline(always)]
    fn down(lines: &[&[Self]], taps: &[i32; 8], _shift: u32, width: usize, out: &mut [i16]) {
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
    fn across(lines: &[&[Self]], taps: &[i32; 8], shift: u32, width: usize, out: &mut [i16]) {
        across_twin(lines, taps, shift, width, out);
    }

    #[inline(always)]
    fn down(lines: &[&[Self]], taps: &[i32; 8], shift: u32, width: usize, out: &mut [i16]) {
        down_twin(lines, taps, shift, width, out);
    }
}
