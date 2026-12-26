//! Scaling and transformation (ITU-T H.265, 8.6.2 to 8.6.4): scaling factors from the scaling
//! lists, scaling of a block's coefficient levels, the inverse DCT of 4 to 32 samples, the
//! inverse DST of 4x4 intra luma blocks, transform skip, and adding the residual to the
//! prediction.
//!
//! Coefficients are kept in 16 bits, as H.265 clips them, and so is what the transform's first
//! stage leaves its second: a stage's sum is of at most 32 products of 16 bits and 90, which 32
//! bits hold whatever the data. A residual past 16 bits, which only damaged data gives, is cut to
//! them, where any sample it is added to is clipped all the same.

use pieria_headers::hevc::ScalingLists;

use crate::inter::put::Target;
use crate::plane::{Plane, Sample, lines_mut, of_either};
use crate::scan::{diagonal_8, positions};
use crate::simd;

pub(crate) mod matrix;
pub(crate) mod stage;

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
#[inline(always)]
fn clip16(v: i32) -> i16 {
    v.clamp(-32768, 32767) as i16
}

/// How a block's coefficient levels are scaled (8.6.3).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Scale<'a> {
    /// The scaling factor of each coefficient, or none for the flat 16.
    factors: Option<&'a [u8]>,
    /// `levelScale[ qP % 6 ] << ( qP / 6 )`.
    level: i64,
    shift: u32,
}

impl<'a> Scale<'a> {
    /// The scaling of a block `1 << log2` across with `qp` the QP of its component.
    pub(crate) fn new(log2: u32, qp: i32, bit_depth: u32, factors: Option<&'a [u8]>) -> Self {
        let level = LEVEL_SCALE.get((qp % 6) as usize).copied().unwrap_or(40);
        Self {
            factors,
            level: level << (qp / 6),
            shift: bit_depth + log2 - 5,
        }
    }

    /// The coefficient of `level` at place `at` of the block.
    #[inline(always)]
    pub(crate) fn of(&self, level: i32, at: usize) -> i16 {
        let factor = match self.factors {
            None => 16,
            Some(f) => f.get(at).map_or(0, |&m| i64::from(m)),
        };
        let v = (i64::from(level) * factor * self.level + (1 << (self.shift - 1))) >> self.shift;
        v.clamp(-32768, 32767) as i16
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

/// Turns a block's coefficients (scaled, but for [`Kind::Bypass`]) into its residual (8.6.2):
/// `extent` the last column and line holding a coefficient that isn't zero, `middle` room for
/// what the first stage leaves the second.
pub(crate) fn inverse(
    kind: Kind,
    coeffs: &[i16],
    residual: &mut [i16],
    middle: &mut [i16],
    log2: u32,
    bit_depth: u32,
    extent: [usize; 2],
) {
    let n = 1usize << log2;
    let shift = 20 - bit_depth;
    match kind {
        Kind::Bypass => {
            for (r, &c) in residual.iter_mut().zip(coeffs) {
                *r = c;
            }
        }
        Kind::Skip => {
            let ts = 5 + log2;
            for (r, &c) in residual.iter_mut().zip(coeffs) {
                *r = clip16(((i32::from(c) << ts) + (1 << (shift - 1))) >> shift);
            }
        }
        Kind::Dct | Kind::Dst => {
            let [last_x, last_y] = extent.map(|v| v.min(n - 1));
            // Columns first, only those that hold a coefficient; each stage leaves its output
            // with lines and columns swapped, so the second is the same again.
            simd::stage(kind, coeffs, n, [last_y + 1, last_x + 1], 7, middle);
            simd::stage(kind, middle, n, [last_x + 1, n], shift, residual);
        }
    }
}

/// The number an inverse DCT gives everywhere if `first`, its first coefficient, is all there is.
pub(crate) fn flat(first: i16, bit_depth: u32) -> i16 {
    let shift = 20 - bit_depth;
    let first = i32::from(clip16((64 * i32::from(first) + 64) >> 7));
    clip16((64 * first + (1 << (shift - 1))) >> shift)
}

/// Adds `flat` to each of the `n` by `n` samples at (`x`, `y`) of `plane`, as [`add`] does with a
/// residual that is `flat` everywhere.
pub(crate) fn add_flat(plane: &mut Plane, x: usize, y: usize, n: usize, flat: i16, bit_depth: u32) {
    /// The size is known as each is compiled, so that every line becomes vectors.
    fn sized<S: Sample, const N: usize>(to: Target<'_, S>, flat: i16, most: i16) {
        // Neither changes the clipped sum, and with them no sum passes 16 bits.
        let flat = flat.clamp(-most, most);
        for line in lines_mut(to.data, to.at, to.stride, N).take(N) {
            let Some(line) = line.first_chunk_mut::<N>() else {
                return;
            };
            *line = line.map(|s| S::from_short((s.short() + flat).clamp(0, most)));
        }
    }
    let most = (1i16 << bit_depth) - 1;
    let (at, stride) = (plane.at(x, y), plane.width);
    of_either!(&mut plane.samples, data => {
        let to = Target { data, at, stride };
        match n {
            4 => sized::<_, 4>(to, flat, most),
            8 => sized::<_, 8>(to, flat, most),
            16 => sized::<_, 16>(to, flat, most),
            _ => sized::<_, 32>(to, flat, most),
        }
    });
}

/// Adds an `n` by `n` residual to the prediction at (`x`, `y`) of `plane`, each sample clipped
/// to `bit_depth` (8.6.7).
pub(crate) fn add(
    plane: &mut Plane,
    x: usize,
    y: usize,
    n: usize,
    residual: &[i16],
    bit_depth: u32,
) {
    let (at, stride) = (plane.at(x, y), plane.width);
    of_either!(&mut plane.samples, data => {
        simd::add_block(Target { data, at, stride }, residual, n, bit_depth);
    });
}

/// Adds the lines of `n` numbers in `residual`, `n` a transform block's size, to those of `to`.
/// The twin of [`simd::add_block`].
pub(crate) fn add_block<S: Sample>(to: Target<'_, S>, residual: &[i16], n: usize, bit_depth: u32) {
    /// The size is known as each is compiled, so that every line becomes vectors.
    fn sized<S: Sample, const N: usize>(to: Target<'_, S>, residual: &[i16], most: i16) {
        let lines = lines_mut(to.data, to.at, to.stride, N);
        for (line, r) in lines.zip(residual.as_chunks::<N>().0) {
            let Some(line) = line.first_chunk_mut::<N>() else {
                return;
            };
            let mut sums = [S::default(); N];
            for (sum, (s, &r)) in sums.iter_mut().zip(line.iter().zip(r)) {
                // A sum past 16 bits saturates, and is clipped all the same.
                *sum = S::from_short(s.short().saturating_add(r).clamp(0, most));
            }
            *line = sums;
        }
    }
    let most = (1i16 << bit_depth) - 1;
    match n {
        4 => sized::<S, 4>(to, residual, most),
        8 => sized::<S, 8>(to, residual, most),
        16 => sized::<S, 16>(to, residual, most),
        _ => sized::<S, 32>(to, residual, most),
    }
}

#[cfg(test)]
mod tests;
