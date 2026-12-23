//! Scaling and transformation (ITU-T H.265, 8.6.2 to 8.6.4): scaling factors from the scaling
//! lists, scaling of a block's coefficient levels, the inverse DCT of 4 to 32 samples, the
//! inverse DST of 4x4 intra luma blocks, transform skip, and adding the residual to the
//! prediction.
//!
//! Sums are kept in 64 bits where a damaged stream's levels could pass 32, and clipped to 16
//! bits where H.265 clips them, so nothing overflows whatever the data.

use pieria_headers::hevc::ScalingLists;

use crate::plane::Plane;
use crate::scan::{diagonal_8, positions};

mod matrix;

use matrix::DCT;

/// The inverse DST's coefficients (8-316), by frequency then by sample.
const DST: [[i32; 4]; 4] = [
    [29, 55, 74, 84],
    [74, 74, 0, -74],
    [84, -29, -74, 55],
    [55, -84, 74, -29],
];

/// `levelScale` (8.6.3).
const LEVEL_SCALE: [i64; 6] = [40, 45, 51, 57, 64, 72];

/// `ScalingFactor` (7.4.5): for each block size and matrix, a factor for each coefficient, a
/// line after another.
#[derive(Debug, Clone)]
pub(crate) struct Factors {
    /// 4x4, 8x8 and 16x16, each for the six matrices; then 32x32 for intra and inter luma.
    sizes: [Vec<u8>; 4],
}

impl Factors {
    /// The factors `lists` give, whose lists are in the bitstream's order.
    pub(crate) fn new(lists: &ScalingLists) -> Self {
        let mut sizes = [16usize, 64, 256, 1024].map(|n| vec![16u8; n * 6]);
        let [s4, s8, s16, s32] = &mut sizes;
        for (m, list) in lists.list_4x4.iter().enumerate() {
            for (&v, &[x, y]) in list.iter().zip(positions(0)) {
                put(s4, m * 16 + usize::from(y) * 4 + usize::from(x), v);
            }
        }
        let spread = |to: &mut Vec<u8>, at: usize, log2: u32, list: &[u8; 64], dc: Option<u8>| {
            let (n, rep) = (1usize << log2, 1usize << (log2 - 3));
            for (&v, &[x, y]) in list.iter().zip(diagonal_8()) {
                for j in 0..rep {
                    for k in 0..rep {
                        let (px, py) = (usize::from(x) * rep + k, usize::from(y) * rep + j);
                        put(to, at + py * n + px, v);
                    }
                }
            }
            if let Some(dc) = dc {
                put(to, at, dc);
            }
        };
        for m in 0..6 {
            if let (Some(l8), Some(l16), Some(&dc)) = (
                lists.list_8x8.get(m),
                lists.list_16x16.get(m),
                lists.dc_16x16.get(m),
            ) {
                spread(s8, m * 64, 3, l8, None);
                spread(s16, m * 256, 4, l16, Some(dc));
            }
        }
        for (m, (list, &dc)) in lists.list_32x32.iter().zip(&lists.dc_32x32).enumerate() {
            spread(s32, m * 3 * 1024, 5, list, Some(dc));
        }
        Self { sizes }
    }

    /// The factors of a block `1 << log2` across of component `c`, intra or inter predicted.
    pub(crate) fn of(&self, log2: u32, c: usize, intra: bool) -> &[u8] {
        let n = 1usize << (2 * log2);
        let matrix = if intra { c } else { 3 + c };
        self.sizes
            .get(log2 as usize - 2)
            .and_then(|s| s.get(matrix * n..(matrix + 1) * n))
            .unwrap_or_default()
    }
}

fn put(to: &mut [u8], at: usize, v: u8) {
    if let Some(e) = to.get_mut(at) {
        *e = v;
    }
}

/// A value clipped to 16 bits, as `CoeffMinY` and `CoeffMaxY` bound it.
#[inline]
fn clip16(v: i64) -> i32 {
    v.clamp(-32768, 32767) as i32
}

/// Scales a block's coefficient levels in place (8.6.3): `factors` its scaling factors, or
/// none for the flat 16, `qp` the QP of its component.
pub(crate) fn scale(
    coeffs: &mut [i32],
    log2: u32,
    qp: i32,
    bit_depth: u32,
    factors: Option<&[u8]>,
) {
    let shift = bit_depth + log2 - 5;
    let level = LEVEL_SCALE.get((qp % 6) as usize).copied().unwrap_or(40) << (qp / 6);
    let round = 1i64 << (shift - 1);
    match factors {
        None => {
            for c in coeffs.iter_mut().filter(|c| **c != 0) {
                *c = clip16((i64::from(*c) * 16 * level + round) >> shift);
            }
        }
        Some(f) => {
            for (c, &m) in coeffs.iter_mut().zip(f).filter(|(c, _)| **c != 0) {
                *c = clip16((i64::from(*c) * i64::from(m) * level + round) >> shift);
            }
        }
    }
}

/// Which transform turns a block's scaled coefficients into its residual.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// The inverse DCT.
    Dct,
    /// The inverse DST of 4x4 intra luma blocks.
    Dst,
    /// None: `transform_skip_flag`.
    Skip,
    /// None, and no scaling either: `cu_transquant_bypass_flag`.
    Bypass,
}

/// One-dimensional inverse transform of `input`'s first `used` values, every `step`th of
/// `input`, into `n` values each passed to `out` (8.6.4.2).
#[inline]
fn one_d(
    kind: Kind,
    n: usize,
    used: usize,
    input: impl Fn(usize) -> i32,
    mut out: impl FnMut(usize, i64),
) {
    let every = 32 / n;
    for i in 0..n {
        let mut sum = 0i64;
        for j in 0..used {
            let coefficient = match kind {
                Kind::Dst => DST.get(j).and_then(|r| r.get(i)).copied().unwrap_or(0),
                _ => DCT
                    .get(j * every)
                    .and_then(|r| r.get(i))
                    .map_or(0, |&v| i32::from(v)),
            };
            sum += i64::from(coefficient) * i64::from(input(j));
        }
        out(i, sum);
    }
}

/// Turns a block's coefficients (scaled, but for [`Kind::Bypass`]) into its residual (8.6.2):
/// `extent` the last column and line holding a coefficient that isn't zero, `middle` room for
/// what the first stage leaves the second.
pub(crate) fn inverse(
    kind: Kind,
    coeffs: &[i32],
    residual: &mut [i32],
    middle: &mut [i32],
    log2: u32,
    bit_depth: u32,
    extent: [usize; 2],
) {
    let n = 1usize << log2;
    let shift = 20 - bit_depth;
    let round = 1i64 << (shift - 1);
    match kind {
        Kind::Bypass => {
            for (r, &c) in residual.iter_mut().zip(coeffs) {
                *r = c;
            }
        }
        Kind::Skip => {
            let ts = 5 + log2;
            for (r, &c) in residual.iter_mut().zip(coeffs) {
                *r = (((i64::from(c) << ts) + round) >> shift) as i32;
            }
        }
        Kind::Dct | Kind::Dst => {
            let [last_x, last_y] = extent;
            // Columns first: each column up to the last holding a coefficient.
            for x in 0..=last_x.min(n - 1) {
                let column = |j: usize| coeffs.get(j * n + x).copied().unwrap_or(0);
                one_d(kind, n, last_y + 1, column, |y, sum| {
                    if let Some(m) = middle.get_mut(y * n + x) {
                        *m = clip16((sum + 64) >> 7);
                    }
                });
            }
            for y in 0..n {
                let row = |j: usize| middle.get(y * n + j).copied().unwrap_or(0);
                one_d(kind, n, last_x + 1, row, |x, sum| {
                    if let Some(r) = residual.get_mut(y * n + x) {
                        *r = ((sum + round) >> shift) as i32;
                    }
                });
            }
        }
    }
}

/// Adds an `n` by `n` residual to the prediction at (`x`, `y`) of `plane`, each sample clipped
/// to `bit_depth` (8.6.7).
pub(crate) fn add(
    plane: &mut Plane,
    x: usize,
    y: usize,
    n: usize,
    residual: &[i32],
    bit_depth: u32,
) {
    let most = (1i32 << bit_depth) - 1;
    for (line, r) in residual.chunks_exact(n).take(n).enumerate() {
        for (s, &r) in plane.row_mut(x, y + line, n).iter_mut().zip(r) {
            *s = (i32::from(*s) + r).clamp(0, most) as u16;
        }
    }
}

#[cfg(test)]
mod tests;
