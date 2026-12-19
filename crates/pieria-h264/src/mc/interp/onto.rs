//! A square block's prediction worked out straight into the picture: its reference samples
//! found as [`super::luma_lines`] and [`super::chroma_lines`] find them, the reference's own
//! rows or a window copied out of it, then filtered from there to the picture's rows by
//! [`simd::luma_to`] and [`simd::chroma_to`], with no prediction held between.

use super::{ROWS, STRIDE, Src, Whole, window};
use crate::simd;

/// Where a square block's prediction is written straight from the reference: a plane, the
/// block's first sample in it and the distance between its rows; and whether the prediction
/// is averaged with the samples there, as the second of two with default weights is.
pub(crate) struct Onto<'p> {
    pub(crate) plane: &'p mut [u8],
    pub(crate) at: (usize, usize),
    pub(crate) mean: bool,
}

/// [`luma_lines`] for a `w` by `w` block, written straight to the picture (`to`) with no
/// prediction held between ([`simd::luma_to`]). Says whether it did; where it didn't, nothing
/// is written and the prediction is to be made and written as before.
pub(crate) fn luma_straight<'a>(
    lines: (impl Fn(usize) -> &'a [u8], Option<Whole<'a>>),
    size: (usize, usize),
    at: (usize, usize),
    mv: [i32; 2],
    w: usize,
    to: Onto<'_>,
) -> bool {
    match w {
        16 => luma_placed::<16, 24, 21>(lines, size, at, mv, to),
        8 => luma_placed::<8, 16, 13>(lines, size, at, mv, to),
        4 => luma_placed::<4, 16, 9>(lines, size, at, mv, to),
        _ => false,
    }
}

/// [`luma_straight`] for a block `W` wide, whose filters load `RW` samples of each of `N`
/// rows. The reference's own rows are read where the filters' loads lie inside them, else a
/// window copied out of it, as for a block that reaches past the picture's edge. Each width
/// is a function of its own, so a block's caller holds none of the other widths' work.
#[inline(never)]
fn luma_placed<'a, const W: usize, const RW: usize, const N: usize>(
    (lines, whole): (impl Fn(usize) -> &'a [u8], Option<Whole<'a>>),
    size: (usize, usize),
    (x, y): (usize, usize),
    mv: [i32; 2],
    to: Onto<'_>,
) -> bool {
    let frac = ((mv[0] & 3) as u8, (mv[1] & 3) as u8);
    if to.mean && !simd::single(frac) {
        return false;
    }
    let at = (
        x as isize + (mv[0] >> 2) as isize - 2,
        y as isize + (mv[1] >> 2) as isize - 2,
    );
    let reach = (W + 5, W + 5);
    if let Some(src) = whole.and_then(|p| p.inside(size, at, reach))
        && simd::luma_to::<W, RW, N>(to.plane, to.at, src, frac, to.mean)
    {
        return true;
    }
    let mut win = [0u8; ROWS * STRIDE];
    window(lines, size, at, reach, &mut win);
    let src = Src {
        data: &win,
        origin: 0,
        stride: STRIDE,
    };
    simd::luma_to::<W, RW, N>(to.plane, to.at, src, frac, to.mean)
}

/// [`chroma_lines`] for a `w` by `w` block, written straight to the picture (`to`) as
/// [`luma_straight`] writes luma ([`simd::chroma_to`]). Says whether it did.
pub(crate) fn chroma_straight<'a>(
    lines: (impl Fn(usize) -> &'a [u8], Option<Whole<'a>>),
    size: (usize, usize),
    at: (usize, usize),
    mv: [i32; 2],
    w: usize,
    to: Onto<'_>,
) -> bool {
    match w {
        8 => chroma_placed::<8, 16, 9>(lines, size, at, mv, to),
        4 => chroma_placed::<4, 8, 5>(lines, size, at, mv, to),
        2 => chroma_placed::<2, 4, 3>(lines, size, at, mv, to),
        _ => false,
    }
}

/// [`chroma_straight`] for a block `W` wide, as [`luma_placed`].
#[inline(never)]
fn chroma_placed<'a, const W: usize, const RW: usize, const N: usize>(
    (lines, whole): (impl Fn(usize) -> &'a [u8], Option<Whole<'a>>),
    size: (usize, usize),
    (x, y): (usize, usize),
    mv: [i32; 2],
    to: Onto<'_>,
) -> bool {
    let at = (
        x as isize + (mv[0] >> 3) as isize,
        y as isize + (mv[1] >> 3) as isize,
    );
    let (fx, fy) = ((mv[0] & 7) as u16, (mv[1] & 7) as u16);
    let weights = [(8 - fx) * (8 - fy), fx * (8 - fy), (8 - fx) * fy, fx * fy];
    let reach = (W + 1, W + 1);
    if let Some(src) = whole.and_then(|p| p.inside(size, at, reach))
        && simd::chroma_to::<W, RW, N>(to.plane, to.at, src, weights, to.mean)
    {
        return true;
    }
    let mut win = [0u8; 9 * STRIDE];
    window(lines, size, at, reach, &mut win);
    let src = Src {
        data: &win,
        origin: 0,
        stride: STRIDE,
    };
    simd::chroma_to::<W, RW, N>(to.plane, to.at, src, weights, to.mean)
}

#[cfg(test)]
mod tests;
