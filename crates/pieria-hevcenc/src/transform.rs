//! The transforms and the quantiser: the inverse ones as ITU-T H.265 has them (8.6.3 and
//! 8.6.4), the forward ones made to undo them.
//!
//! A block is `n` lines of `n` values, 4 to 32. The forward transform is the transpose of the
//! inverse one's matrix, which is orthogonal but for rounding, with shifts that leave the
//! coefficients where the quantiser of 8.6.3 expects them: `2^(15 - depth - log2(n))` times an
//! orthonormal transform's.

use crate::tables::matrix::DCT;
use crate::tables::{LEVEL_SCALE, QUANT_SCALE};

/// One line through the transform: `x` to `out`, both `n` long.
#[inline(always)]
fn line(n: usize, forward: bool, x: &[i32; 32], out: &mut [i32; 32]) {
    let rows = DCT.iter().step_by(32 / n);
    if forward {
        for (to, row) in out.iter_mut().zip(rows) {
            *to = row
                .iter()
                .zip(x)
                .take(n)
                .map(|(&m, &v)| i32::from(m) * v)
                .sum();
        }
        return;
    }
    *out = [0; 32];
    for (row, &v) in rows.zip(x).take(n) {
        if v != 0 {
            for (to, &m) in out.iter_mut().zip(row).take(n) {
                *to += i32::from(m) * v;
            }
        }
    }
}

/// Transforms each column of `from` into a line of `to`, rounding by `shift` bits.
#[inline(always)]
fn columns(n: usize, forward: bool, shift: u32, from: &[i16], to: &mut [i16]) {
    let round = 1 << (shift - 1);
    let (mut x, mut out) = ([0; 32], [0; 32]);
    for (i, to) in to.chunks_exact_mut(n).take(n).enumerate() {
        let column = from.iter().skip(i).step_by(n);
        for (v, &f) in x.iter_mut().zip(column) {
            *v = i32::from(f);
        }
        line(n, forward, &x, &mut out);
        for (t, &o) in to.iter_mut().zip(&out) {
            *t = ((o + round) >> shift).clamp(-32768, 32767) as i16;
        }
    }
}

/// The forward transform of the residual `block` of `depth` bits, in place.
pub(crate) fn forward(n: usize, depth: u32, block: &mut [i16], scratch: &mut [i16]) {
    let log2 = n.ilog2();
    columns(n, true, log2 + depth - 9, block, scratch);
    columns(n, true, log2 + 6, scratch, block);
}

/// The inverse transform (8.6.4.2) of the coefficients `block` to a residual of `depth` bits,
/// in place.
pub(crate) fn inverse(n: usize, depth: u32, block: &mut [i16], scratch: &mut [i16]) {
    columns(n, false, 7, block, scratch);
    columns(n, false, 20 - depth, scratch, block);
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
}

impl Quantiser {
    /// Quantises the coefficients `block` in place, and says whether any level is left.
    pub(crate) fn quantise(&self, n: usize, block: &mut [i16]) -> bool {
        let scale = QUANT_SCALE
            .get((self.qp % 6) as usize)
            .copied()
            .unwrap_or(0);
        let bits = 14 + self.qp / 6 + 15 - self.depth - n.ilog2();
        let add = (self.round << bits) >> 10;
        let mut any = false;
        for c in block.iter_mut().take(n * n) {
            let level = (i64::from(c.unsigned_abs()) * i64::from(scale) + add) >> bits;
            let level = level.min(32767) as i16;
            *c = if *c < 0 { -level } else { level };
            any |= level != 0;
        }
        any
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
