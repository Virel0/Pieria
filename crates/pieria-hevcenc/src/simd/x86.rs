//! x86-64: SSE4.1, checked for at run time.

use std::arch::x86_64::{
    __m128i, _mm_add_epi16, _mm_add_epi32, _mm_add_epi64, _mm_cvtsi32_si128, _mm_cvtsi128_si32,
    _mm_hadd_epi32, _mm_loadl_epi64, _mm_loadu_si128, _mm_madd_epi16, _mm_movemask_epi8,
    _mm_or_si128, _mm_packs_epi32, _mm_sad_epu8, _mm_set_epi8, _mm_set1_epi16, _mm_set1_epi32,
    _mm_setzero_si128, _mm_shuffle_epi8, _mm_shuffle_epi32, _mm_sra_epi32, _mm_storel_epi64,
    _mm_storeu_si128, _mm_sub_epi16, _mm_unpackhi_epi16, _mm_unpackhi_epi32, _mm_unpackhi_epi64,
    _mm_unpacklo_epi16, _mm_unpacklo_epi32, _mm_unpacklo_epi64,
};

use crate::pixels::Lines;
use crate::transform::{Scale, Step, matrix};

mod blocks;
mod interp;
mod inverse;
mod levels;
mod look;
mod offsets;
mod quantise;
mod transform;

/// Calls a function compiled for SSE4.1.
macro_rules! checked {
    ($call:expr) => {
        // SAFETY: `super` calls this only when matching a `Level` of SSE4.1, which only
        // `super::level` and `super::sets` make, after `is_x86_feature_detected!("sse4.1")`
        // said the processor has it; the function called needs nothing else.
        unsafe { $call }
    };
}

/// [`crate::pixels::hadamard_twin`] on x86-64.
#[inline(always)]
pub(super) fn hadamard(block: &[[i16; 8]; 8]) -> u32 {
    checked!(hadamard_sse41(block))
}

/// [`crate::transform::along_twin`] on x86-64, for lines of 8, 16 and 32.
#[cfg(any(test, feature = "kernels"))]
#[inline(always)]
pub(super) fn along(n: usize, shift: u32, from: &[i16], to: &mut [i16]) {
    checked!(along_sse41(n, shift, from, to));
}

/// [`crate::pixels::apart_twin`] on x86-64.
#[inline(always)]
pub(super) fn apart(a: &[u8], b: &[u8]) -> u32 {
    checked!(apart_sse41(a, b))
}

/// [`crate::pixels::sad_twin`] on x86-64, for blocks 8, 16, 32 or 64 across.
#[inline(always)]
pub(super) fn sad(a: Lines<'_, u8>, b: Lines<'_, u8>, size: [usize; 2], most: u64) -> u32 {
    checked!(blocks::sad(a, b, size, most))
}

/// [`crate::look::sad_twin`] on x86-64.
#[inline(always)]
pub(super) fn sad8(a: Lines<'_, u8>, b: Lines<'_, u8>) -> u32 {
    checked!(look::sad8(a, b))
}

/// [`crate::look::squares_twin`] on x86-64.
#[inline(always)]
pub(super) fn squares8(a: Lines<'_, u8>, b: Lines<'_, u8>) -> u32 {
    checked!(look::squares8(a, b))
}

/// [`crate::look::near_twin`] on x86-64.
#[inline(always)]
pub(super) fn near8(block: Lines<'_, u8>, around: Lines<'_, u8>) -> [u32; 8] {
    checked!(look::near8(block, around))
}

/// [`crate::look::spread_twin`] on x86-64.
#[inline(always)]
pub(super) fn spread8(block: Lines<'_, u8>) -> [u32; 2] {
    checked!(look::spread8(block))
}

/// [`crate::pixels::left_twin`] on x86-64, for bytes.
#[inline(always)]
pub(super) fn left_bytes(source: Lines<'_, u8>, means: [Lines<'_, u16>; 2], n: usize) -> [u32; 2] {
    checked!(blocks::left_bytes(source, means, n))
}

/// [`crate::pixels::left_twin`] on x86-64, for samples of two bytes.
#[inline(always)]
pub(super) fn left_words(source: Lines<'_, u16>, means: [Lines<'_, u16>; 2], n: usize) -> [u32; 2] {
    checked!(blocks::left_words(source, means, n))
}

/// [`crate::sao::sorted_twin`] on x86-64, for bytes.
#[inline(always)]
pub(super) fn sorted(source: &[u8], line: &[u8], sides: [&[u8]; 2]) -> [[i32; 2]; 4] {
    checked!(offsets::sorted(source, line, sides))
}

/// [`crate::sao::offset_twin`] on x86-64, for bytes.
#[inline(always)]
pub(super) fn offset(line: &[u8], sides: [&[u8]; 2], by: [i8; 4], out: &mut [u8]) {
    checked!(offsets::offset(line, sides, by, out));
}

/// [`crate::pixels::squares_twin`] on x86-64, for bytes.
#[inline(always)]
pub(super) fn squares(from: Lines<'_, u8>, other: Lines<'_, u16>, n: usize) -> u64 {
    checked!(blocks::squares(from, other, n))
}

/// [`crate::scan::gathered_twin`] on x86-64.
#[inline(always)]
pub(super) fn gathered(lines: [&[i16; 4]; 4], scan: usize) -> ([i16; 16], u32) {
    checked!(levels::gathered(lines, scan))
}

/// [`crate::pixels::turn_twin`] on x86-64, for blocks of 8, 16 and 32.
#[inline(always)]
pub(super) fn turn(n: usize, block: &mut [u16]) {
    checked!(turn_by(n, block));
}

/// [`crate::inter::across_twin`] on x86-64, for bytes.
#[inline(always)]
pub(super) fn across(lines: &[&[u8]], taps: &[i32; 8], width: usize, out: &mut [i16]) {
    checked!(interp::across(lines, taps, width, out));
}

/// [`crate::inter::across_twin`] on x86-64, for samples of 10 bits.
#[inline(always)]
pub(super) fn across_deep(lines: &[&[u16]], taps: &[i32; 8], width: usize, out: &mut [i16]) {
    checked!(interp::across_deep(lines, taps, width, out));
}

/// [`crate::inter::down_twin`] on x86-64, for samples of 10 bits.
#[inline(always)]
pub(super) fn down_deep(lines: &[&[u16]], taps: &[i32; 8], width: usize, out: &mut [i16]) {
    checked!(interp::down_deep(lines, taps, width, out));
}

/// [`crate::inter::down_twin`] on x86-64, for bytes.
#[inline(always)]
pub(super) fn down_bytes(lines: &[&[u8]], taps: &[i32; 8], width: usize, out: &mut [i16]) {
    checked!(interp::down(lines, taps, width, out));
}

/// [`crate::inter::again_twin`] on x86-64.
#[inline(always)]
pub(super) fn down_again(from: &[i16], taps: &[i32; 8], width: usize, out: &mut [i16]) {
    checked!(interp::down_again(from, taps, width, out));
}

/// [`crate::transform::forward_twin`] on x86-64, and with `step` [`crate::transform::Quantiser`]'s
/// levels.
#[inline(always)]
pub(super) fn forward(
    n: usize,
    depth: u32,
    step: Option<&Step>,
    block: &mut [i16],
    scratch: &mut [i16],
) -> bool {
    match (n, block.first_chunk_mut()) {
        (4, Some(block)) => checked!(transform::forward_4(depth, step, block)),
        (8, _) => checked!(transform::forward::<8>(depth, step, block, scratch)),
        (16, _) => checked!(transform::forward::<16>(depth, step, block, scratch)),
        _ => checked!(transform::forward::<32>(depth, step, block, scratch)),
    }
}

/// [`crate::transform::inverse_twin`] on x86-64.
#[inline(always)]
pub(super) fn inverse(n: usize, depth: u32, block: &mut [i16], scratch: &mut [i16]) {
    match (n, block.first_chunk_mut()) {
        (4, Some(block)) => checked!(inverse::inverse_4(depth, block)),
        (8, _) => checked!(inverse::inverse::<8>(depth, block, scratch)),
        (16, _) => checked!(inverse::inverse::<16>(depth, block, scratch)),
        _ => checked!(inverse::inverse::<32>(depth, block, scratch)),
    }
}

/// [`crate::transform::Scale::twin`] on x86-64, for whole eights.
#[inline(always)]
pub(super) fn scale(scale: &Scale, block: &mut [i16]) {
    checked!(quantise::scale(scale, block));
}

/// The eight numbers of an array.
#[inline]
#[target_feature(enable = "sse4.1")]
fn load(from: &[i16; 8]) -> __m128i {
    // SAFETY: the array holds the 16 bytes read.
    unsafe { _mm_loadu_si128(from.as_ptr().cast()) }
}

/// Writes eight numbers to an array.
#[inline]
#[target_feature(enable = "sse4.1")]
fn store(v: __m128i, to: &mut [i16; 8]) {
    // SAFETY: the array takes the 16 bytes written.
    unsafe { _mm_storeu_si128(to.as_mut_ptr().cast(), v) };
}

/// The four 32-bit lanes of `v` added up.
#[inline]
#[target_feature(enable = "sse4.1")]
fn total(v: __m128i) -> i32 {
    let halves = _mm_add_epi32(v, _mm_shuffle_epi32(v, 0b00_00_11_10));
    _mm_cvtsi128_si32(_mm_add_epi32(
        halves,
        _mm_shuffle_epi32(halves, 0b00_00_00_01),
    ))
}

/// Lines for columns.
#[inline]
#[target_feature(enable = "sse4.1")]
fn turned([a, b, c, d, e, f, g, h]: [__m128i; 8]) -> [__m128i; 8] {
    let pairs = |a, b| (_mm_unpacklo_epi16(a, b), _mm_unpackhi_epi16(a, b));
    let ((a, b), (c, d), (e, f), (g, h)) = (pairs(a, b), pairs(c, d), pairs(e, f), pairs(g, h));
    let fours = |a, b| (_mm_unpacklo_epi32(a, b), _mm_unpackhi_epi32(a, b));
    let ((a, c), (b, d), (e, g), (f, h)) = (fours(a, c), fours(b, d), fours(e, g), fours(f, h));
    let eights = |a, b| (_mm_unpacklo_epi64(a, b), _mm_unpackhi_epi64(a, b));
    let ((a, e), (c, g), (b, f), (d, h)) = (eights(a, e), eights(c, g), eights(b, f), eights(d, h));
    [a, e, c, g, b, f, d, h]
}

/// The block 8 across that starts at `at` in a block `n` across.
#[inline]
#[target_feature(enable = "sse4.1")]
fn square(block: &[u16], n: usize, at: usize) -> [__m128i; 8] {
    std::array::from_fn(
        |k| match block.get(at + k * n..).and_then(<[u16]>::first_chunk) {
            Some(line) => blocks::words(line),
            None => _mm_setzero_si128(),
        },
    )
}

/// Writes one back.
#[inline]
#[target_feature(enable = "sse4.1")]
fn set_square(block: &mut [u16], n: usize, at: usize, lines: [__m128i; 8]) {
    for (k, line) in lines.into_iter().enumerate() {
        if let Some(to) = block
            .get_mut(at + k * n..)
            .and_then(<[u16]>::first_chunk_mut::<8>)
        {
            // SAFETY: the array takes the 16 bytes written.
            unsafe { _mm_storeu_si128(to.as_mut_ptr().cast(), line) };
        }
    }
}

/// Lines for columns, each two blocks of 8x8 across the diagonal from each other at a time.
#[inline]
#[target_feature(enable = "sse4.1")]
fn turn_by(n: usize, block: &mut [u16]) {
    for y in (0..n).step_by(8) {
        for x in (0..=y).step_by(8) {
            let (low, high) = (x * n + y, y * n + x);
            let (a, b) = (square(block, n, low), square(block, n, high));
            set_square(block, n, low, turned(b));
            set_square(block, n, high, turned(a));
        }
    }
}

/// [`blocks::hadamard`] of a block.
#[inline]
#[target_feature(enable = "sse4.1")]
fn hadamard_sse41(block: &[[i16; 8]; 8]) -> u32 {
    blocks::hadamard(block.each_ref().map(|line| load(line)))
}

/// The sums of the first half of `line` and the second half backwards into the first of
/// `folded`, and their differences into the other, if 16 bits hold any that two numbers of the
/// line can make. Says whether they do.
#[inline]
#[target_feature(enable = "sse4.1")]
fn fold(line: &[i16], folded: &mut [[i16; 16]; 2]) -> bool {
    let eights = line.as_chunks::<8>().0;
    let backwards = _mm_set_epi8(1, 0, 3, 2, 5, 4, 7, 6, 9, 8, 11, 10, 13, 12, 15, 14);
    // Added to a number from -2^14 up to 2^14, this leaves it from 0 up to 2^15.
    let middle = _mm_set1_epi16(1 << 14);
    let mut past = _mm_setzero_si128();
    let [sums, differences] = folded;
    let to = sums
        .as_chunks_mut::<8>()
        .0
        .iter_mut()
        .zip(differences.as_chunks_mut::<8>().0);
    let from = eights.iter().zip(eights.iter().rev());
    for ((sum, difference), (a, b)) in to.zip(from).take(eights.len() / 2) {
        // SAFETY: each array holds the 16 bytes read.
        let (a, b) = unsafe {
            (
                _mm_loadu_si128(a.as_ptr().cast()),
                _mm_loadu_si128(b.as_ptr().cast()),
            )
        };
        past = _mm_or_si128(past, _mm_add_epi16(a, middle));
        past = _mm_or_si128(past, _mm_add_epi16(b, middle));
        let b = _mm_shuffle_epi8(b, backwards);
        // SAFETY: each array takes the 16 bytes written.
        unsafe {
            _mm_storeu_si128(sum.as_mut_ptr().cast(), _mm_add_epi16(a, b));
            _mm_storeu_si128(difference.as_mut_ptr().cast(), _mm_sub_epi16(a, b));
        }
    }
    _mm_movemask_epi8(past) & 0xAAAA == 0
}

/// [`along_line`] for each of the `n` lines of `from`.
#[cfg(any(test, feature = "kernels"))]
#[inline]
#[target_feature(enable = "sse4.1")]
fn along_sse41(n: usize, shift: u32, from: &[i16], to: &mut [i16]) {
    let lines = from.chunks_exact(n).zip(to.chunks_exact_mut(n));
    for (from, to) in lines.take(n) {
        along_line(n, shift, from, to);
    }
}

/// A line's products with each basis function are added in pairs into 32 bits, which the
/// transforms' numbers stay within; four functions' sums are brought into one register,
/// rounded, and packed into 16 bits, which clamps them as the twin does. The functions read
/// the same from both ends, every second one but for its sign: half the products do for a line
/// of 16 or 32 that [`fold`]s.
#[inline]
#[target_feature(enable = "sse4.1")]
fn along_line(n: usize, shift: u32, from: &[i16], to: &mut [i16]) {
    let round = _mm_set1_epi32(1 << (shift - 1));
    let by = _mm_cvtsi32_si128(shift as i32);
    let mut functions = matrix(n);
    let mut folded = [[0; 16]; 2];
    let [even, odd] = if n >= 16 && fold(from, &mut folded) {
        folded
            .each_ref()
            .map(|half| half.get(..n / 2).unwrap_or_default())
    } else {
        [from, from]
    };
    for to in to.as_chunks_mut::<4>().0 {
        let mut sum = |from: &[i16]| {
            let function = functions.next().map_or(&[][..], |f| &f[..]);
            let pairs = from
                .as_chunks::<8>()
                .0
                .iter()
                .zip(function.as_chunks::<8>().0);
            pairs.fold(_mm_setzero_si128(), |sum, (a, b)| {
                _mm_add_epi32(sum, _mm_madd_epi16(load(a), load(b)))
            })
        };
        let (a, b, c, d) = (sum(even), sum(odd), sum(even), sum(odd));
        let all = _mm_hadd_epi32(_mm_hadd_epi32(a, b), _mm_hadd_epi32(c, d));
        let all = _mm_sra_epi32(_mm_add_epi32(all, round), by);
        let packed = _mm_packs_epi32(all, all);
        // SAFETY: the array takes the 8 bytes written.
        unsafe { _mm_storel_epi64(to.as_mut_ptr().cast(), packed) };
    }
}

/// Sixteen bytes at a time, then eight, then one by one.
#[inline]
#[target_feature(enable = "sse4.1")]
fn apart_sse41(a: &[u8], b: &[u8]) -> u32 {
    let count = a.len().min(b.len());
    let (Some(a), Some(b)) = (a.get(..count), b.get(..count)) else {
        return 0;
    };
    let ((a16, a_rest), (b16, b_rest)) = (a.as_chunks::<16>(), b.as_chunks::<16>());
    let mut sum = _mm_setzero_si128();
    for (a, b) in a16.iter().zip(b16) {
        // SAFETY: each array holds the 16 bytes read.
        let (a, b) = unsafe {
            (
                _mm_loadu_si128(a.as_ptr().cast()),
                _mm_loadu_si128(b.as_ptr().cast()),
            )
        };
        sum = _mm_add_epi64(sum, _mm_sad_epu8(a, b));
    }
    let ((a8, a_rest), (b8, b_rest)) = (a_rest.as_chunks::<8>(), b_rest.as_chunks::<8>());
    for (a, b) in a8.iter().zip(b8) {
        // SAFETY: each array holds the 8 bytes read.
        let (a, b) = unsafe {
            (
                _mm_loadl_epi64(a.as_ptr().cast()),
                _mm_loadl_epi64(b.as_ptr().cast()),
            )
        };
        sum = _mm_add_epi64(sum, _mm_sad_epu8(a, b));
    }
    let both = _mm_add_epi64(sum, _mm_unpackhi_epi64(sum, sum));
    let rest: u32 = a_rest
        .iter()
        .zip(b_rest)
        .map(|(&a, &b)| u32::from(a.abs_diff(b)))
        .sum();
    _mm_cvtsi128_si32(both) as u32 + rest
}
