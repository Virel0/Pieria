//! A square block's inter prediction worked out from the reference plane's rows straight to
//! where it lies in the picture's (ITU-T H.264, 8.4.2.2): the rows the filters read are
//! checked to lie in the reference once and the rows written in the picture once, each by a
//! [`Window`], and no prediction is held between. A quarter sample, the mean of two of the
//! filters' samples, is the first written and the second averaged with it where it lies; and
//! the second of two predictions with default weights is averaged with the first the same
//! way (8-273).

use super::block::mean;
use super::window::Window;
use crate::mc::interp::{self, Src};

#[cfg(target_arch = "aarch64")]
use super::aarch64::{has_neon as has_unit, rows as unit};
#[cfg(target_arch = "x86_64")]
use super::x86::{has_sse2 as has_unit, rows as unit};

/// Whether a luma sample at fraction (`fx`, `fy`) comes from one filter, and not as the mean
/// of two samples (table 8-12): the whole and the half samples.
pub(crate) fn single((fx, fy): (u8, u8)) -> bool {
    fx & 1 == 0 && fy & 1 == 0
}

/// Copies the `W` by `W` samples of `from` from its row `r` and column `c` to `to`, or where
/// `mean` writes their means with the samples there.
#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
#[inline(always)]
fn whole<const W: usize, const RW: usize, const N: usize>(
    from: &Window<'_, RW, N, &[u8]>,
    to: &mut Window<'_, W, W>,
    (r, c): (usize, usize),
    with_mean: bool,
) {
    for i in 0..W {
        let samples = from.part::<W>(r + i, c);
        let samples = if with_mean {
            mean(&to.row(i), &samples)
        } else {
            samples
        };
        to.put(i, 0, samples);
    }
}

/// The luma prediction (8.4.2.2.1) of a `W` by `W` block at fraction `frac` of a sample, in
/// quarters, written over the rows of `plane` from `first`, `stride` apart, or where `mean`
/// its means with the samples there. `src` holds the block's reference samples with 2 rows
/// and columns before them and 3 after, as [`interp::luma_lines`] takes them; `RW` is how
/// many samples of a row the filters load (`W + 5` at least: 24 for 16, else 16) and `N` the
/// rows, `W + 5`.
///
/// Says whether it did. It writes nothing where `N` rows of `RW` samples don't lie in `src`'s
/// data, the block's rows don't lie in `plane`, rows of either would overlap, or `mean` is
/// asked at a fraction that is itself a mean of two samples ([`single`]).
#[inline(always)]
pub(crate) fn luma_to<const W: usize, const RW: usize, const N: usize>(
    plane: &mut [u8],
    (first, stride): (usize, usize),
    src: Src<'_>,
    frac: (u8, u8),
    with_mean: bool,
) -> bool {
    #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
    if has_unit() {
        if RW < W + 5 || N < W + 5 || (with_mean && !single(frac)) {
            return false;
        }
        let windows = (
            Window::<RW, N, &[u8]>::over(src.data, src.origin, src.stride),
            Window::<W, W>::new(plane, first, stride),
        );
        let (Some(from), Some(mut to)) = windows else {
            return false;
        };
        luma_at(&from, &mut to, frac, with_mean);
        return true;
    }
    interp::luma_to_twin::<W, RW, N>(plane, (first, stride), src, frac, with_mean)
}

/// [`luma_to`] between two windows: each fraction's samples by table 8-12, the second of a
/// quarter sample's two averaged over the first.
#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
#[inline(always)]
fn luma_at<const W: usize, const RW: usize, const N: usize>(
    from: &Window<'_, RW, N, &[u8]>,
    to: &mut Window<'_, W, W>,
    (fx, fy): (u8, u8),
    with_mean: bool,
) {
    // The nearer whole or half sample of a quarter one: the row or column after, for 3.
    let (qx, qy) = (2 + usize::from(fx == 3), 2 + usize::from(fy == 3));
    match (fx, fy) {
        (0, 0) => whole(from, to, (2, 2), with_mean),
        (2, 0) => unit::luma_h(from, to, 2, with_mean),
        (_, 0) => {
            whole(from, to, (2, qx), false);
            unit::luma_h(from, to, 2, true);
        }
        (0, 2) => unit::luma_v(from, to, 2, with_mean),
        (0, _) => {
            whole(from, to, (qy, 2), false);
            unit::luma_v(from, to, 2, true);
        }
        (2, 2) => unit::luma_c(from, to, with_mean),
        (2, _) => {
            unit::luma_c(from, to, false);
            unit::luma_h(from, to, qy, true);
        }
        (_, 2) => {
            unit::luma_c(from, to, false);
            unit::luma_v(from, to, qx, true);
        }
        _ => {
            unit::luma_h(from, to, qy, false);
            unit::luma_v(from, to, qx, true);
        }
    }
}

/// The chroma prediction (8.4.2.2.2) of a `W` by `W` block with the bilinear filter's
/// `weights` (each at most 64, summing to 64), written over the rows of `plane` from `first`,
/// `stride` apart, or where `mean` its means with the samples there. `src` holds the block's
/// reference samples with a row and a column after them; `RW` is how many samples of a row
/// the filter loads (`W + 1` at least: 16 for 8, 8 for 4, 4 for 2) and `N` the rows, `W + 1`.
///
/// Says whether it did. It writes nothing where `N` rows of `RW` samples don't lie in `src`'s
/// data, the block's rows don't lie in `plane`, or rows of either would overlap.
#[inline(always)]
pub(crate) fn chroma_to<const W: usize, const RW: usize, const N: usize>(
    plane: &mut [u8],
    (first, stride): (usize, usize),
    src: Src<'_>,
    weights: [u16; 4],
    with_mean: bool,
) -> bool {
    #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
    if has_unit() {
        if RW < W + 1 || N < W + 1 {
            return false;
        }
        let windows = (
            Window::<RW, N, &[u8]>::over(src.data, src.origin, src.stride),
            Window::<W, W>::new(plane, first, stride),
        );
        let (Some(from), Some(mut to)) = windows else {
            return false;
        };
        if weights == [64, 0, 0, 0] {
            whole(&from, &mut to, (0, 0), with_mean);
        } else {
            unit::chroma(&from, &mut to, weights, with_mean);
        }
        return true;
    }
    interp::chroma_to_twin::<W, RW, N>(plane, (first, stride), src, weights, with_mean)
}

#[cfg(test)]
mod tests;
