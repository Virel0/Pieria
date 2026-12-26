//! Quantisation, which the specification leaves to the encoder, and the scaling it gives the
//! decoder (ITU-T H.264, 8.5.9 to 8.5.13), with flat scaling matrices.
//!
//! The decoder makes a coefficient `d = level · V · 2^(QP / 6)` (a quarter of that in an 8x8
//! block) and adds `d / 64` of its basis picture. The forward transform's value `W` holds as
//! much of that picture as `W / (p · q)`, `p` and `q` being the inner products of its row and
//! column vectors with the basis's. So the level that gives `W` back is `64 W / (p q V 2^(QP /
//! 6))`: a multiplier for each `QP % 6` and kind of place, worked out below, and a shift.

use crate::simd;
use crate::tables::{ZIGZAG_4X4, ZIGZAG_8X8};
use crate::transform::{inverse_4, inverse_8, largest};

/// `normAdjust4x4` (8-315) for `QP % 6`: at places with both coordinates even, both odd, and
/// the rest.
const NORM_4X4: [[u64; 3]; 6] = [
    [10, 16, 13],
    [11, 18, 14],
    [13, 20, 16],
    [14, 23, 18],
    [16, 25, 20],
    [18, 29, 23],
];

/// `normAdjust8x8` (8-318) for `QP % 6`: its six values.
const NORM_8X8: [[u64; 6]; 6] = [
    [20, 18, 32, 19, 25, 24],
    [22, 19, 35, 21, 28, 26],
    [26, 23, 42, 24, 33, 31],
    [28, 25, 45, 26, 35, 33],
    [32, 28, 51, 30, 40, 38],
    [36, 32, 58, 34, 46, 43],
];

/// The inner product of each forward 4x4 vector with the inverse's of the same number.
const PRODUCT_4: [u64; 4] = [4, 5, 4, 5];

/// The same for 8x8, in thirty-seconds: 8, 289 / 32 and 5.
const PRODUCT_8: [u64; 8] = [256, 289, 160, 289, 256, 289, 160, 289];

/// A `QP % 6`'s multipliers and `normAdjust` values by raster place.
#[derive(Debug)]
struct Factors {
    /// Of 2^15 in a 4x4 block, and 2^16 in an 8x8 one.
    by_4x4: [i16; 16],
    norm_4x4: [i16; 16],
    by_8x8: [i16; 64],
    norm_8x8: [i16; 64],
}

/// The column of [`NORM_8X8`] of the place at row `i`, column `j` (8-317).
const fn class_8x8(i: usize, j: usize) -> usize {
    match (i % 4, j % 4) {
        (0, 0) => 0,
        (1 | 3, 1 | 3) => 1,
        (2, 2) => 2,
        (0, 1 | 3) | (1 | 3, 0) => 3,
        (0, 2) | (2, 0) => 4,
        _ => 5,
    }
}

/// The factors for each `QP % 6`.
#[allow(
    clippy::indexing_slicing,
    reason = "worked out at compile time, where an index past a table stops the build"
)]
static FACTORS: [Factors; 6] = {
    const NONE: Factors = Factors {
        by_4x4: [0; 16],
        norm_4x4: [0; 16],
        by_8x8: [0; 64],
        norm_8x8: [0; 64],
    };
    let mut all = [NONE; 6];
    let mut m = 0;
    while m < 6 {
        let mut p = 0;
        while p < 64 {
            let (i, j) = (p / 8, p % 8);
            let v = NORM_8X8[m][class_8x8(i, j)];
            // 2^16 · 256 / (p q V), the products in thirty-seconds, to the nearest.
            let under = PRODUCT_8[i] * PRODUCT_8[j] * v;
            all[m].by_8x8[p] = (((1 << 34) + under / 2) / under) as i16;
            all[m].norm_8x8[p] = v as i16;
            if p < 16 {
                let (i, j) = (p / 4, p % 4);
                let class = if i % 2 == 0 && j % 2 == 0 {
                    0
                } else if i % 2 == 1 && j % 2 == 1 {
                    1
                } else {
                    2
                };
                let v = NORM_4X4[m][class];
                // 2^15 · 64 / (p q V), to the nearest.
                let under = PRODUCT_4[i] * PRODUCT_4[j] * v;
                all[m].by_4x4[p] = (((1 << 21) + under / 2) / under) as i16;
                all[m].norm_4x4[p] = v as i16;
            }
            p += 1;
        }
        m += 1;
    }
    all
};

/// The most a block's scaled coefficients may add up to, whatever their signs, each as many
/// times as the inverse transform may take it: every sum on its way to the samples then keeps
/// to the 16 bits the format gives them (8.5.12 and 8.5.13), its halves' rounding counted.
const WIDEST: i32 = (1 << 15) - 64;

/// The most [`largest`] may be for the same.
const LARGEST: i32 = WIDEST / 20 * 17;

/// The first `QP / 6` whose steps can take a block of samples past 16 bits. At finer ones a
/// search over residuals of 255 either way found no sum above 28,000.
const WIDE: u32 = 7;

/// Takes from `levels`, of the scaled coefficients `scaled`, the last ones in `scan`'s order
/// until a decoder can hold all sums of its inverse transform, whose one dimension is `one`.
fn narrow<const N: usize, const A: usize>(
    levels: &mut [i16; A],
    scaled: &[i32; A],
    scan: &[u8; A],
    one: fn([i32; N]) -> [i32; N],
) {
    // An 8x8 block's odd rows and columns are taken up to one and a half times (8.5.13.2).
    let times = |p: usize| if N == 8 { 2 + p as i32 % 2 } else { 2 };
    let most = |p: usize, d: i32| d.abs() * times(p / 8) * times(p % 8) / 4;
    let mut sum: i32 = scaled.iter().enumerate().map(|(p, &d)| most(p, d)).sum();
    if sum <= WIDEST || largest(scaled, one) <= LARGEST {
        return;
    }
    for p in scan.iter().rev().map(|&p| usize::from(p)) {
        if sum <= WIDEST {
            break;
        }
        if let (Some(level), Some(&d)) = (levels.get_mut(p), scaled.get(p)) {
            *level = 0;
            sum -= most(p, d);
        }
    }
}

/// How blocks are quantised at one QP and scaled back.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Quant {
    factors: &'static Factors,
    /// `QP / 6`.
    shift: u32,
    /// What is added before the shift, in sixths of what one more level takes: two or one, so
    /// that values under two thirds or five sixths of it give no level. The rounding offsets
    /// follow Sullivan and Sun, "On dead-zone plus uniform threshold scalar quantization" (VCIP
    /// 2005).
    sixths: i32,
}

/// `level · 2^bits` for the magnitude `v`, as a level of `v`'s sign.
#[inline(always)]
fn level(v: i32, by: i32, round: i32, bits: u32) -> i32 {
    let magnitude = (v.abs() * by + round) >> bits;
    // Negated without a branch where `v` is negative.
    let sign = v >> 31;
    (magnitude ^ sign) - sign
}

/// The levels of a block `w`, `round` being added to each product before its shift by `bits`,
/// in plain Rust.
pub(crate) fn levels_twin<const N: usize>(
    w: &[i16; N],
    by: &[i16; N],
    (round, bits): (i32, u32),
) -> [i16; N] {
    let mut out = [0; N];
    for ((out, &w), &by) in out.iter_mut().zip(w).zip(by) {
        *out = level(i32::from(w), i32::from(by), round, bits) as i16;
    }
    out
}

impl Quant {
    /// The quantiser at `qp`, 0 to 51, which gives levels from two thirds of one on if `low`, or
    /// else from five sixths on.
    pub(crate) fn new(qp: u8, low: bool) -> Self {
        let [f0, f1, f2, f3, f4, f5] = &FACTORS;
        let factors = match qp % 6 {
            0 => f0,
            1 => f1,
            2 => f2,
            3 => f3,
            4 => f4,
            _ => f5,
        };
        Self {
            factors,
            shift: u32::from(qp / 6),
            sixths: if low { 2 } else { 1 },
        }
    }

    /// The offset that rounds a product of `bits` bits past the point.
    #[inline(always)]
    fn round(&self, bits: u32) -> i32 {
        ((1 << bits) / 6) * self.sixths
    }

    /// The levels of the transformed 4x4 block `w`, by raster place.
    pub(crate) fn levels_4x4(&self, w: &[i16; 16]) -> [i16; 16] {
        let bits = 15 + self.shift;
        let rounding = (self.round(bits), bits);
        simd::levels(simd::level(), w, &self.factors.by_4x4, rounding)
    }

    /// Whether blocks may need [`Quant::narrowed_4x4`] or [`Quant::narrowed_8x8`]: luma's alone,
    /// as chroma's quantiser goes to 39.
    pub(crate) fn wide(&self) -> bool {
        self.shift >= WIDE
    }

    /// The 4x4 block of `levels`, less those with which a decoder couldn't hold all sums. If its
    /// DC term is coded elsewhere, `mean` is what that is scaled to.
    #[cold]
    #[inline(never)]
    pub(crate) fn narrowed_4x4(&self, mut levels: [i16; 16], mean: Option<i32>) -> [i16; 16] {
        let mut scaled = self.scaled_4x4(&levels);
        let [dc, ..] = &mut scaled;
        *dc = mean.unwrap_or(*dc);
        narrow(&mut levels, &scaled, &ZIGZAG_4X4, inverse_4);
        levels
    }

    /// The same for an 8x8 block.
    #[cold]
    #[inline(never)]
    pub(crate) fn narrowed_8x8(&self, mut levels: [i16; 64]) -> [i16; 64] {
        let scaled = self.scaled_8x8(&levels);
        narrow(&mut levels, &scaled, &ZIGZAG_8X8, inverse_8);
        levels
    }

    /// The scaled coefficients of the 4x4 block of `levels` (8.5.12.1).
    pub(crate) fn scaled_4x4(&self, levels: &[i16; 16]) -> [i32; 16] {
        let mut out = [0; 16];
        for ((out, &l), &v) in out.iter_mut().zip(levels).zip(&self.factors.norm_4x4) {
            *out = (i32::from(l) * i32::from(v)) << self.shift;
        }
        out
    }

    /// The levels of the transformed 8x8 block `w`.
    pub(crate) fn levels_8x8(&self, w: &[i16; 64]) -> [i16; 64] {
        let bits = 16 + self.shift;
        let rounding = (self.round(bits), bits);
        simd::levels(simd::level(), w, &self.factors.by_8x8, rounding)
    }

    /// The scaled coefficients of the 8x8 block of `levels` (8.5.13.1).
    pub(crate) fn scaled_8x8(&self, levels: &[i16; 64]) -> [i32; 64] {
        let mut out = [0; 64];
        for ((out, &l), &v) in out.iter_mut().zip(levels).zip(&self.factors.norm_8x8) {
            *out = (((i32::from(l) * i32::from(v)) << self.shift) + 2) >> 2;
        }
        out
    }

    /// The first factor and value of a 4x4 block's: those of DC terms.
    #[inline(always)]
    fn dc(&self) -> (i32, i32) {
        let ([by, ..], [norm, ..]) = (&self.factors.by_4x4, &self.factors.norm_4x4);
        (i32::from(*by), i32::from(*norm))
    }

    /// The levels of Intra_16x16's luma DC terms `w`, transformed ([`crate::transform`]).
    pub(crate) fn levels_luma_dc(&self, w: &[i32; 16]) -> [i16; 16] {
        let bits = 17 + self.shift;
        let (by, round) = (self.dc().0, self.round(bits));
        w.map(|w| level(w, by, round, bits) as i16)
    }

    /// The scaled DC terms of the luma blocks, from their levels transformed (8.5.10).
    pub(crate) fn scaled_luma_dc(&self, f: &[i32; 16]) -> [i32; 16] {
        let norm = self.dc().1;
        f.map(|f| (((f * norm) << self.shift) + 2) >> 2)
    }

    /// The levels of a chroma component's DC terms `w`, transformed.
    pub(crate) fn levels_chroma_dc(&self, w: [i32; 4]) -> [i16; 4] {
        let bits = 16 + self.shift;
        let (by, round) = (self.dc().0, self.round(bits));
        w.map(|w| level(w, by, round, bits) as i16)
    }

    /// The scaled DC terms of a chroma component, from their levels transformed (8.5.11.2).
    pub(crate) fn scaled_chroma_dc(&self, f: [i32; 4]) -> [i32; 4] {
        let norm = self.dc().1;
        f.map(|f| ((f * norm) << self.shift) >> 1)
    }
}

#[cfg(test)]
pub(crate) mod tests;
