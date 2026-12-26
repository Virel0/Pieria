//! Luma prediction at quarters of a sample (table 8-12) by the kernels of its halves.

use super::{PITCH, Src};
use crate::sample::Kernels;

/// The luma samples at quarter samples (`fx`, `fy`), one of them odd, of a block `w` by `h` from
/// `src` (table 8-12), into `out`: the means of the two whole or half samples nearest, by the
/// kernels of each.
pub(crate) fn quarter<S: Kernels>(
    src: Src<'_, S>,
    fractions: (i32, i32),
    (w, h): (usize, usize),
    out: &mut [S; 256],
) {
    match w {
        16 => quarter_w::<S, 16>(src, fractions, h, out),
        8 => quarter_w::<S, 8>(src, fractions, h, out),
        _ => quarter_w::<S, 4>(src, fractions, h, out),
    }
}

/// [`quarter`] for a block `W` samples wide.
#[inline(always)]
fn quarter_w<S: Kernels, const W: usize>(
    src: Src<'_, S>,
    (fx, fy): (i32, i32),
    h: usize,
    out: &mut [S; 256],
) {
    let wh = (W, h);
    // The half samples of the row below, or the column right, where they are the nearer.
    let (row, column) = (2 + usize::from(fy == 3), 2 + usize::from(fx == 3));
    if fy == 0 {
        S::luma_horizontal(src, 2, wh, out);
        return nearer::<S, W>(src, (2, column), h, out);
    }
    if fx == 0 {
        S::luma_vertical(src, 2, wh, out);
        return nearer::<S, W>(src, (row, 2), h, out);
    }
    let mut other = [S::default(); 256];
    if fx == 2 {
        S::luma_centre(src, wh, out);
        S::luma_horizontal(src, row, wh, &mut other);
    } else if fy == 2 {
        S::luma_centre(src, wh, out);
        S::luma_vertical(src, column, wh, &mut other);
    } else {
        S::luma_horizontal(src, row, wh, out);
        S::luma_vertical(src, column, wh, &mut other);
    }
    S::average(out, &other, wh);
}

/// Replaces each half sample of the `W` x `h` block `out` by its mean, rounded up, with the whole
/// sample nearest it (table 8-12's quarter samples beside a whole one): those of `src` from row
/// `r` and column `c` on.
#[inline(always)]
fn nearer<S: Kernels, const W: usize>(
    src: Src<'_, S>,
    (r, c): (usize, usize),
    h: usize,
    out: &mut [S; 256],
) {
    let mut lines = src.lines(r, c);
    for row in out.as_chunks_mut::<PITCH>().0.iter_mut().take(h) {
        let (Some(half), Some(whole)) = (row.first_chunk_mut::<W>(), lines.row().first_chunk())
        else {
            return;
        };
        *half = S::means(half, whole);
    }
}
