//! Warped motion (7.11.3.5 to 7.11.3.8): the affine model fitted to a block's neighbours, its
//! split into two shears, and the prediction of a block through them.

use pieria_av1_tables::{DIV_LUT, WARPED_FILTERS};

use super::{Geometry, Rounding};
use crate::block::Block;
use crate::mvpred::WarpSamples;
use crate::plane::{Lines, Sample};
use crate::util::{at, round2, round2_signed};

/// `WARPEDMODEL_PREC_BITS` and the constants beside it.
const PREC_BITS: u32 = 16;
const DIV_LUT_BITS: u32 = 8;
const DIV_LUT_PREC_BITS: u32 = 14;
const REDUCE_BITS: u32 = 6;
const DIFF_PREC_BITS: u32 = 10;
const PIXEL_PREC_SHIFTS: i64 = 64;
const LS_MV_MAX: i64 = 256;
const TRANS_CLAMP: i64 = 1 << 23;
const NONDIAG_CLAMP: i64 = 1 << 13;

/// The resolve divisor process: `divShift` and `divFactor` for dividing by `d`.
fn resolve_divisor(d: i64) -> (u32, i64) {
    let magnitude = d.unsigned_abs();
    let n = 63 - magnitude.max(1).leading_zeros();
    let e = magnitude - (1 << n);
    let f = if n > DIV_LUT_BITS {
        (e + (1 << (n - DIV_LUT_BITS - 1))) >> (n - DIV_LUT_BITS)
    } else {
        e << (DIV_LUT_BITS - n)
    };
    let factor = i64::from(at(&DIV_LUT, f as usize));
    (n + DIV_LUT_PREC_BITS, if d < 0 { -factor } else { factor })
}

/// `Round2Signed( v * factor, shift )` without overflow.
fn divide(v: i64, factor: i64, shift: u32) -> i64 {
    let product = i128::from(v) * i128::from(factor);
    let rounded = if shift == 0 {
        product.abs()
    } else {
        (product.abs() + (1 << (shift - 1))) >> shift.min(126)
    };
    let rounded = rounded.min(i128::from(i64::MAX)) as i64;
    if product < 0 { -rounded } else { rounded }
}

/// The two shears of an affine model: `alpha`, `beta`, `gamma` and `delta`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Shear {
    alpha: i64,
    beta: i64,
    gamma: i64,
    delta: i64,
}

/// The setup shear process: the shears of `params`, if the model is one warping can use
/// (`warpValid`).
pub(crate) fn setup_shear(params: &[i32; 6]) -> Option<Shear> {
    let p = params.map(i64::from);
    let clip = |v: i64| v.clamp(-32768, 32767);
    let alpha0 = clip(p[2] - (1 << PREC_BITS));
    let beta0 = clip(p[3]);
    let (shift, factor) = resolve_divisor(p[2]);
    let gamma0 = clip(divide(p[4] << PREC_BITS, factor, shift));
    let delta0 = clip(p[5] - divide(p[3] * p[4], factor, shift) - (1 << PREC_BITS));
    let reduce = |v: i64| round2_signed(v, REDUCE_BITS) << REDUCE_BITS;
    let shear = Shear {
        alpha: reduce(alpha0),
        beta: reduce(beta0),
        gamma: reduce(gamma0),
        delta: reduce(delta0),
    };
    let valid = 4 * shear.alpha.abs() + 7 * shear.beta.abs() < (1 << PREC_BITS)
        && 4 * shear.gamma.abs() + 4 * shear.delta.abs() < (1 << PREC_BITS);
    valid.then_some(shear)
}

/// An affine model a block can be warped by, and its shears.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Warp {
    params: [i32; 6],
    shear: Shear,
}

impl Warp {
    /// The model of `params`, if warping can use it.
    pub(crate) fn of(params: [i32; 6]) -> Option<Self> {
        let shear = setup_shear(&params)?;
        Some(Self { params, shear })
    }

    /// The model fitted to the block's samples (`LocalWarpParams`), if there is one.
    pub(crate) fn fitted(b: &Block) -> Option<Self> {
        warp_estimation(b, &b.warp).and_then(Self::of)
    }

    /// Where the centre of the 8x8 section at (`x`, `y`) of a block's plane lies in the
    /// reference plane, in 1/65536 of a sample.
    fn centre(&self, g: &Geometry, x: usize, y: usize) -> (i64, i64) {
        let p = self.params.map(i64::from);
        let src_x = ((g.x + x + 4) << g.sub_x) as i64;
        let src_y = ((g.y + y + 4) << g.sub_y) as i64;
        let dst_x = p[2] * src_x + p[3] * src_y + p[0];
        let dst_y = p[4] * src_x + p[5] * src_y + p[1];
        (dst_x >> g.sub_x, dst_y >> g.sub_y)
    }

    /// How many rows of the reference plane from its first the block's prediction reads.
    pub(super) fn reach(&self, g: &Geometry) -> usize {
        // The centres' places are linear in the sections': the lowest is a corner's.
        let last = |n: usize| (n.div_ceil(8).max(1) - 1) * 8;
        let corners = [
            (0, 0),
            (last(g.w), 0),
            (0, last(g.h)),
            (last(g.w), last(g.h)),
        ];
        let lowest = corners.map(|(x, y)| self.centre(g, x, y).1 >> PREC_BITS);
        // The filters read seven rows below a section's centre.
        g.rows_to(lowest.into_iter().max().unwrap_or(0) + 7)
    }
}

/// `ls_product( a, b )`.
fn ls_product(a: i64, b: i64) -> i64 {
    ((a * b) >> 2) + (a + b)
}

/// The warp estimation process: `LocalWarpParams` fitted to `samples` for the block, if the
/// fit succeeds (`LocalValid`).
pub(crate) fn warp_estimation(b: &Block, samples: &WarpSamples) -> Option<[i32; 6]> {
    let (mut a00, mut a01, mut a11) = (0i64, 0i64, 0i64);
    let (mut bx, mut by) = ([0i64; 2], [0i64; 2]);
    let mid_y = (b.row * 4 + b.h4 * 2) as i64 - 1;
    let mid_x = (b.col * 4 + b.w4 * 2) as i64 - 1;
    let (suy, sux) = (mid_y * 8, mid_x * 8);
    let (mvy, mvx) = (i64::from(b.mv[0][0]), i64::from(b.mv[0][1]));
    let (duy, dux) = (suy + mvy, sux + mvx);
    for cand in samples.cand.iter().take(samples.count) {
        let c = cand.map(i64::from);
        let (sy, sx, dy, dx) = (c[0] - suy, c[1] - sux, c[2] - duy, c[3] - dux);
        if (sx - dx).abs() < LS_MV_MAX && (sy - dy).abs() < LS_MV_MAX {
            a00 += ls_product(sx, sx) + 8;
            a01 += ls_product(sx, sy) + 4;
            a11 += ls_product(sy, sy) + 8;
            bx[0] += ls_product(sx, dx) + 8;
            bx[1] += ls_product(sy, dx) + 4;
            by[0] += ls_product(sx, dy) + 4;
            by[1] += ls_product(sy, dy) + 8;
        }
    }
    let det = a00 * a11 - a01 * a01;
    if det == 0 {
        return None;
    }
    let (shift, mut factor) = resolve_divisor(det);
    let mut shift = shift as i32 - PREC_BITS as i32;
    if shift < 0 {
        factor <<= -shift;
        shift = 0;
    }
    let one = 1i64 << PREC_BITS;
    let nondiag =
        |v: i64| divide(v, factor, shift as u32).clamp(-NONDIAG_CLAMP + 1, NONDIAG_CLAMP - 1);
    let diag = |v: i64| {
        divide(v, factor, shift as u32).clamp(one - NONDIAG_CLAMP + 1, one + NONDIAG_CLAMP - 1)
    };
    let p2 = diag(a11 * bx[0] - a01 * bx[1]);
    let p3 = nondiag(-a01 * bx[0] + a00 * bx[1]);
    let p4 = nondiag(a11 * by[0] - a01 * by[1]);
    let p5 = diag(-a01 * by[0] + a00 * by[1]);
    let vx = mvx * (1 << (PREC_BITS - 3)) - (mid_x * (p2 - one) + mid_y * p3);
    let vy = mvy * (1 << (PREC_BITS - 3)) - (mid_x * p4 + mid_y * (p5 - one));
    let trans = |v: i64| v.clamp(-TRANS_CLAMP, TRANS_CLAMP - 1);
    Some([trans(vx), trans(vy), p2, p3, p4, p5].map(|v| v as i32))
}

/// The block warp process for every 8x8 section of a block: `pred`, `g.w` samples a row,
/// takes the block warped by `warp` from `reference`.
pub(crate) fn block_warp<T: Sample>(
    reference: Lines<'_, T>,
    g: &Geometry,
    warp: &Warp,
    rounding: Rounding,
    pred: &mut [i16],
) {
    let shear = warp.shear;
    let (last_x, last_y) = (g.last_x as i64, g.last_y as i64);
    let taps = |offset: i64| {
        let at = (round2(offset as i32, DIFF_PREC_BITS) as i64 + PIXEL_PREC_SHIFTS).clamp(0, 192)
            as usize;
        WARPED_FILTERS.get(at * 8..at * 8 + 8).unwrap_or_default()
    };
    for i8 in 0..g.h.div_ceil(8) {
        for j8 in 0..g.w.div_ceil(8) {
            let (x4, y4) = warp.centre(g, j8 * 8, i8 * 8);
            let (ix4, sx4) = (x4 >> PREC_BITS, x4 & ((1 << PREC_BITS) - 1));
            let (iy4, sy4) = (y4 >> PREC_BITS, y4 & ((1 << PREC_BITS) - 1));
            let mut intermediate = [[0i32; 8]; 15];
            for (row, i1) in intermediate.iter_mut().zip(-7i64..8) {
                let y = (iy4 + i1).clamp(0, last_y) as usize;
                for (out, i2) in row.iter_mut().zip(-4i64..4) {
                    let filter = taps(sx4 + shear.alpha * i2 + shear.beta * i1);
                    let mut s = 0i32;
                    for (i3, &tap) in filter.iter().enumerate() {
                        let x = (ix4 + i2 - 3 + i3 as i64).clamp(0, last_x) as usize;
                        let sample: i32 = reference.get(x, y).into();
                        s += i32::from(tap) * sample;
                    }
                    *out = round2(s, rounding.round0);
                }
            }
            for i1 in -4i64..4.min(g.h as i64 - i8 as i64 * 8 - 4) {
                for i2 in -4i64..4.min(g.w as i64 - j8 as i64 * 8 - 4) {
                    let filter = taps(sy4 + shear.gamma * i2 + shear.delta * i1);
                    let mut s = 0i32;
                    for (i3, &tap) in filter.iter().enumerate() {
                        let row = at(&intermediate, (i1 + i3 as i64 + 4) as usize);
                        s += i32::from(tap) * at(&row, (i2 + 4) as usize);
                    }
                    let to = (i8 * 8 + (i1 + 4) as usize) * g.w + j8 * 8 + (i2 + 4) as usize;
                    if let Some(slot) = pred.get_mut(to) {
                        *slot = (round2(s, rounding.round1) - rounding.bias) as i16;
                    }
                }
            }
        }
    }
}
