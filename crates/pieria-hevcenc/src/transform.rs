//! The transforms and the quantiser: the inverse ones as ITU-T H.265 has them (8.6.3 and
//! 8.6.4), the forward ones made to undo them.
//!
//! A block is `n` lines of `n` values, 4 to 32. The forward transform is the transpose of the
//! inverse one's matrix, which is orthogonal but for rounding, with shifts that leave the
//! coefficients where the quantiser of 8.6.3 expects them: `2^(15 - depth - log2(n))` times an
//! orthonormal transform's.

use crate::simd;
use crate::tables::matrix::DCT;
use crate::tables::{LEVEL_SCALE, QUANT_SCALE};

/// The matrix as 16-bit numbers: products of two of those, summed, are what processors'
/// vector instructions do best.
static WIDE: [[i16; 32]; 32] = wide();

#[allow(clippy::indexing_slicing, reason = "worked out at compile time")]
const fn wide() -> [[i16; 32]; 32] {
    let mut out = [[0; 32]; 32];
    let mut k = 0;
    while k < 32 {
        let mut i = 0;
        while i < 32 {
            out[k][i] = DCT[k][i] as i16;
            i += 1;
        }
        k += 1;
    }
    out
}

/// The basis functions of the transform of `N` points, each cut to its `N` values.
#[inline(always)]
fn basis<const N: usize>() -> impl Iterator<Item = &'static [i16; N]> {
    WIDE.iter()
        .step_by(32 / N)
        .filter_map(|line| line.first_chunk::<N>())
}

/// `sums` plus `line` times `by`.
#[inline(always)]
fn add_scaled<const N: usize>(sums: &mut [i32; N], line: &[i16; N], by: i16) {
    for (s, &v) in sums.iter_mut().zip(line) {
        *s += i32::from(v) * i32::from(by);
    }
}

/// `sums` rounded by `shift` bits into `to`, within 16 bits.
#[inline(always)]
fn rounded<const N: usize>(sums: &[i32; N], shift: u32, to: &mut [i16; N]) {
    let round = 1 << (shift - 1);
    for (t, &s) in to.iter_mut().zip(sums) {
        *t = ((s + round) >> shift).clamp(-32768, 32767) as i16;
    }
}

/// The forward transform of a block of `N` lines of `N`: down its columns, then along its
/// lines, in place.
#[inline(always)]
fn forward_n<const N: usize>(depth: u32, block: &mut [i16], scratch: &mut [i16]) {
    let log2 = N.ilog2();
    let (lines, between) = (block.as_chunks_mut::<N>().0, scratch.as_chunks_mut::<N>().0);
    // Each line of the result is the lines of the block, each times one number.
    for (to, function) in between.iter_mut().zip(basis::<N>()) {
        let mut sums = [0i32; N];
        for (line, &by) in lines.iter().zip(function) {
            add_scaled(&mut sums, line, by);
        }
        rounded(&sums, log2 + depth - 9, to);
    }
    for (to, from) in lines.iter_mut().zip(between.iter()) {
        along_line(log2 + 6, from, to);
    }
}

/// One line through the forward transform: the sums of `from`'s products with each basis
/// function, rounded by `shift` bits into `to`, within 16 bits.
#[inline(always)]
fn along_line<const N: usize>(shift: u32, from: &[i16; N], to: &mut [i16; N]) {
    let round = 1 << (shift - 1);
    for (t, function) in to.iter_mut().zip(basis::<N>()) {
        let products = function.iter().zip(from);
        let sum: i32 = products.map(|(&m, &v)| i32::from(m) * i32::from(v)).sum();
        *t = ((sum + round) >> shift).clamp(-32768, 32767) as i16;
    }
}

/// Each of the `n` lines of `n` of `from` through the forward transform into `to`: 4 to 32,
/// rounding by `shift` bits, 1 to 16.
#[cfg(any(test, feature = "kernels"))]
pub(crate) fn along_twin(n: usize, shift: u32, from: &[i16], to: &mut [i16]) {
    fn lines<const N: usize>(shift: u32, from: &[i16], to: &mut [i16]) {
        let pairs = to
            .as_chunks_mut::<N>()
            .0
            .iter_mut()
            .zip(from.as_chunks::<N>().0);
        for (to, from) in pairs.take(N) {
            along_line(shift, from, to);
        }
    }
    match n {
        4 => lines::<4>(shift, from, to),
        8 => lines::<8>(shift, from, to),
        16 => lines::<16>(shift, from, to),
        32 => lines::<32>(shift, from, to),
        _ => {}
    }
}

/// The matrix's lines for the transform of `n` points.
#[cfg(target_arch = "x86_64")]
pub(crate) fn matrix(n: usize) -> impl Iterator<Item = &'static [i16; 32]> {
    WIDE.iter().step_by(32 / n.clamp(1, 32))
}

/// The inverse transform (8.6.4.2) of a block of `N` lines of `N`: down its columns, then
/// along its lines, in place. Lines and columns of zeros, which most blocks end in, are passed
/// over.
#[inline(always)]
fn inverse_n<const N: usize>(depth: u32, block: &mut [i16], scratch: &mut [i16]) {
    let (lines, between) = (block.as_chunks_mut::<N>().0, scratch.as_chunks_mut::<N>().0);
    // How many lines hold coefficients, and how many columns.
    let filled = |line: &&[i16; N]| line.iter().any(|&c| c != 0);
    let used = lines
        .iter()
        .take(N)
        .rposition(|l| filled(&l))
        .map_or(0, |last| last + 1);
    let width = |line: &[i16; N]| {
        line.iter()
            .rposition(|&c| c != 0)
            .map_or(0, |last| last + 1)
    };
    let across = lines.iter().take(used).map(width).max().unwrap_or(0);
    for (y, to) in between.iter_mut().enumerate().take(N) {
        let mut sums = [0i32; N];
        for (line, function) in lines.iter().zip(basis::<N>()).take(used) {
            let by = function.get(y).copied().unwrap_or(0);
            add_scaled(&mut sums, line, by);
        }
        rounded(&sums, 7, to);
    }
    for (to, from) in lines.iter_mut().zip(between.iter()).take(N) {
        let mut sums = [0i32; N];
        for (&by, function) in from.iter().zip(basis::<N>()).take(across) {
            if by != 0 {
                add_scaled(&mut sums, function, by);
            }
        }
        rounded(&sums, 20 - depth, to);
    }
}

/// The forward transform of the residual `block` of `depth` bits, `n` lines of `n`, in place.
pub(crate) fn forward(n: usize, depth: u32, block: &mut [i16], scratch: &mut [i16]) {
    simd::forward(simd::level(), n, depth, block, scratch);
}

/// [`forward`] in plain Rust.
#[inline(always)]
pub(crate) fn forward_twin(n: usize, depth: u32, block: &mut [i16], scratch: &mut [i16]) {
    match n {
        4 => forward_n::<4>(depth, block, scratch),
        8 => forward_n::<8>(depth, block, scratch),
        16 => forward_n::<16>(depth, block, scratch),
        _ => forward_n::<32>(depth, block, scratch),
    }
}

/// The inverse transform (8.6.4.2) of the coefficients `block` to a residual of `depth` bits,
/// in place.
pub(crate) fn inverse(n: usize, depth: u32, block: &mut [i16], scratch: &mut [i16]) {
    match n {
        4 => inverse_n::<4>(depth, block, scratch),
        8 => inverse_n::<8>(depth, block, scratch),
        16 => inverse_n::<16>(depth, block, scratch),
        _ => inverse_n::<32>(depth, block, scratch),
    }
}

/// The `n` lines of `n` of `from` as the columns of `to`.
#[cfg(target_arch = "x86_64")]
pub(crate) fn turn(n: usize, from: &[i16], to: &mut [i16]) {
    for (x, line) in to.chunks_exact_mut(n).enumerate().take(n) {
        for (t, &f) in line.iter_mut().zip(from.iter().skip(x).step_by(n)) {
            *t = f;
        }
    }
}

/// A quantiser for blocks of one size: `QpY` or `QpC` plus the offset of the bit depth, and
/// how far below a half a level's remainder still rounds up.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Quantiser {
    /// `qP`, with `QpBdOffset`.
    pub(crate) qp: u32,
    /// The samples' bits.
    pub(crate) depth: u32,
    /// The part of a step from which a coefficient rounds up, in 1024ths.
    pub(crate) round: i64,
    /// Whether no level is kept, whatever the coefficients.
    pub(crate) bare: bool,
}

impl Quantiser {
    /// Quantises the coefficients `block` in place, and says whether any level is left.
    pub(crate) fn quantise(&self, n: usize, block: &mut [i16]) -> bool {
        let scale = QUANT_SCALE
            .get((self.qp % 6) as usize)
            .copied()
            .unwrap_or(0);
        if self.bare {
            block.iter_mut().take(n * n).for_each(|c| *c = 0);
            return false;
        }
        let bits = 14 + self.qp / 6 + 15 - self.depth - n.ilog2();
        // Within 32 bits: a magnitude of 15 bits times a scale of 15, and under half a step.
        let (scale, add) = (scale as u32, ((self.round << bits) >> 10) as u32);
        let mut any = 0;
        for c in block.iter_mut().take(n * n) {
            let level = (u32::from(c.unsigned_abs()) * scale + add) >> bits;
            let level = level.min(32767) as i16;
            *c = if *c < 0 { -level } else { level };
            any |= level;
        }
        any != 0
    }

    /// Scales the levels `block` back to coefficients (8.6.3), in place.
    pub(crate) fn scale(&self, n: usize, block: &mut [i16]) {
        let scale = LEVEL_SCALE
            .get((self.qp % 6) as usize)
            .copied()
            .unwrap_or(0);
        let scale = i64::from(16 * scale) << (self.qp / 6);
        let shift = self.depth + n.ilog2() - 5;
        let round = 1 << (shift - 1);
        for c in block.iter_mut().take(n * n) {
            let value = (i64::from(*c) * scale + round) >> shift;
            *c = value.clamp(-32768, 32767) as i16;
        }
    }
}

#[cfg(test)]
mod tests;
