//! The interpolation filters in plain Rust, a row at a time from a block's reference samples
//! ([`Src`]), each loop's rows side by side so the compiler can vectorize them: what processors
//! without vector code run, and the twins the `simd` module's filters are compared with.

use super::{PITCH, ROWS, Src};
use crate::sample::Sample;

/// A 6-tap filter's sum (8-241) of six samples.
#[inline(always)]
fn tap(a: i32, b: i32, c: i32, d: i32, e: i32, f: i32) -> i32 {
    a - 5 * b + 20 * c + 20 * d - 5 * e + f
}

/// A half sample from its 6-tap sum (8-243): rounded, then clipped to the samples' bits.
#[inline(always)]
fn half<S: Sample>(sum: i32) -> S {
    S::clip((sum + 16) >> 5)
}

/// Row `r` of `src` from column `c`, `W` samples; none where they aren't there, which no
/// caller asks for.
#[inline(always)]
fn row<S, const W: usize>(src: Src<'_, S>, r: usize, c: usize) -> &[S] {
    let at = src.at(r, c);
    src.data.get(at..at + W).unwrap_or_default()
}

/// Writes the half samples `b` (horizontal) of rows `r0..r0 + h` of `src` into `out`.
fn horizontal<S: Sample, const W: usize>(src: Src<'_, S>, r0: usize, h: usize, out: &mut [S; 256]) {
    for (y, o) in out
        .as_chunks_mut::<PITCH>()
        .0
        .iter_mut()
        .take(h)
        .enumerate()
    {
        let r = r0 + y;
        let s = |c| row::<S, W>(src, r, c);
        let lanes = o
            .iter_mut()
            .zip(s(0))
            .zip(s(1))
            .zip(s(2))
            .zip(s(3))
            .zip(s(4))
            .zip(s(5));
        for ((((((o, &a), &b), &c), &d), &e), &f) in lanes {
            let v = [a, b, c, d, e, f].map(S::int);
            *o = half(tap(v[0], v[1], v[2], v[3], v[4], v[5]));
        }
    }
}

/// Writes the half samples `h` (vertical) of columns `c0..c0 + W` of `src` into `out`, for `h`
/// rows.
fn vertical<S: Sample, const W: usize>(src: Src<'_, S>, c0: usize, h: usize, out: &mut [S; 256]) {
    for (y, o) in out
        .as_chunks_mut::<PITCH>()
        .0
        .iter_mut()
        .take(h)
        .enumerate()
    {
        let s = |k| row::<S, W>(src, y + k, c0);
        let lanes = o
            .iter_mut()
            .zip(s(0))
            .zip(s(1))
            .zip(s(2))
            .zip(s(3))
            .zip(s(4))
            .zip(s(5));
        for ((((((o, &a), &b), &c), &d), &e), &f) in lanes {
            let v = [a, b, c, d, e, f].map(S::int);
            *o = half(tap(v[0], v[1], v[2], v[3], v[4], v[5]));
        }
    }
}

/// Writes the centre half samples `j` (8-245) into `out`: the horizontal sums of every row of
/// `src`, unrounded, then their vertical sums.
fn centre<S: Sample, const W: usize>(src: Src<'_, S>, h: usize, out: &mut [S; 256]) {
    let mut sums = [[0i32; 16]; ROWS];
    for (r, line) in sums.iter_mut().take(h + 5).enumerate() {
        let s = |c| row::<S, W>(src, r, c);
        let lanes = line
            .iter_mut()
            .zip(s(0))
            .zip(s(1))
            .zip(s(2))
            .zip(s(3))
            .zip(s(4))
            .zip(s(5));
        for ((((((o, &a), &b), &c), &d), &e), &f) in lanes {
            let v = [a, b, c, d, e, f].map(S::int);
            *o = tap(v[0], v[1], v[2], v[3], v[4], v[5]);
        }
    }
    for (y, o) in out
        .as_chunks_mut::<PITCH>()
        .0
        .iter_mut()
        .take(h)
        .enumerate()
    {
        let s = |k: usize| sums.get(y + k).and_then(|l| l.get(..W)).unwrap_or(&[]);
        let lanes = o
            .iter_mut()
            .zip(s(0))
            .zip(s(1))
            .zip(s(2))
            .zip(s(3))
            .zip(s(4))
            .zip(s(5));
        for ((((((o, &a), &b), &c), &d), &e), &f) in lanes {
            let v = [a, b, c, d, e, f];
            let sum = v[0] - 5 * v[1] + 20 * v[2] + 20 * v[3] - 5 * v[4] + v[5];
            *o = S::clip((sum + 512) >> 10);
        }
    }
}

/// Writes the integer samples of rows from `r0` and columns from `c0` of `src` into `out`.
pub(super) fn integer<S: Sample, const W: usize>(
    src: Src<'_, S>,
    (c0, r0): (usize, usize),
    h: usize,
    out: &mut [S; 256],
) {
    for (y, o) in out
        .as_chunks_mut::<PITCH>()
        .0
        .iter_mut()
        .take(h)
        .enumerate()
    {
        if let Some(o) = o.get_mut(..W) {
            o.copy_from_slice(row::<S, W>(src, r0 + y, c0));
        }
    }
}

/// Replaces each sample of `out` by its mean with the same sample of `other`.
fn average<S: Sample, const W: usize>(out: &mut [S; 256], other: &[S; 256], h: usize) {
    for (o, p) in out
        .as_chunks_mut::<PITCH>()
        .0
        .iter_mut()
        .zip(other.as_chunks::<PITCH>().0.iter())
        .take(h)
    {
        for (o, &p) in o.iter_mut().zip(p).take(W) {
            *o = o.mean(p);
        }
    }
}

/// [`horizontal`] for a block `w` (16, 8 or 4) wide: the twin of [`simd::luma_horizontal`].
pub(crate) fn horizontal_twin<S: Sample>(
    src: Src<'_, S>,
    r0: usize,
    (w, h): (usize, usize),
    out: &mut [S; 256],
) {
    match w {
        16 => horizontal::<S, 16>(src, r0, h, out),
        8 => horizontal::<S, 8>(src, r0, h, out),
        _ => horizontal::<S, 4>(src, r0, h, out),
    }
}

/// [`vertical`] for a block `w` wide: the twin of [`simd::luma_vertical`].
pub(crate) fn vertical_twin<S: Sample>(
    src: Src<'_, S>,
    c0: usize,
    (w, h): (usize, usize),
    out: &mut [S; 256],
) {
    match w {
        16 => vertical::<S, 16>(src, c0, h, out),
        8 => vertical::<S, 8>(src, c0, h, out),
        _ => vertical::<S, 4>(src, c0, h, out),
    }
}

/// [`centre`] for a block `w` wide: the twin of [`simd::luma_centre`].
pub(crate) fn centre_twin<S: Sample>(src: Src<'_, S>, (w, h): (usize, usize), out: &mut [S; 256]) {
    match w {
        16 => centre::<S, 16>(src, h, out),
        8 => centre::<S, 8>(src, h, out),
        _ => centre::<S, 4>(src, h, out),
    }
}

/// [`average`] for a block `w` wide: the twin of [`simd::average`].
pub(crate) fn average_twin<S: Sample>(
    out: &mut [S; 256],
    other: &[S; 256],
    (w, h): (usize, usize),
) {
    match w {
        16 => average::<S, 16>(out, other, h),
        8 => average::<S, 8>(out, other, h),
        _ => average::<S, 4>(out, other, h),
    }
}

/// The luma samples at quarters (`fx`, `fy`) of a sample, one of them odd, of a block `w` by
/// `h` (table 8-12), each the mean of two samples made by themselves: the twin of
/// [`simd::luma_quarter`].
pub(crate) fn quarter_twin<S: Sample>(
    src: Src<'_, S>,
    (fx, fy): (i32, i32),
    wh: (usize, usize),
    out: &mut [S; 256],
) {
    let (row, column) = (2 + usize::from(fy == 3), 2 + usize::from(fx == 3));
    let mut other = [S::default(); 256];
    // The first sample is `G` or `j`, or the horizontal half sample; the second is the half
    // sample beside it on the vector's side.
    match (fx % 2, fy % 2) {
        (1, 0) if fy == 0 => {
            whole_twin(src, (column, 2), wh, out);
            horizontal_twin(src, 2, wh, &mut other);
        }
        (0, 1) if fx == 0 => {
            whole_twin(src, (2, row), wh, out);
            vertical_twin(src, 2, wh, &mut other);
        }
        (0, _) => {
            centre_twin(src, wh, out);
            horizontal_twin(src, row, wh, &mut other);
        }
        (_, 0) => {
            centre_twin(src, wh, out);
            vertical_twin(src, column, wh, &mut other);
        }
        _ => {
            horizontal_twin(src, row, wh, out);
            vertical_twin(src, column, wh, &mut other);
        }
    }
    average_twin(out, &other, wh);
}

/// [`integer`] for a block `w` wide.
fn whole_twin<S: Sample>(
    src: Src<'_, S>,
    at: (usize, usize),
    (w, h): (usize, usize),
    out: &mut [S; 256],
) {
    match w {
        16 => integer::<S, 16>(src, at, h, out),
        8 => integer::<S, 8>(src, at, h, out),
        _ => integer::<S, 4>(src, at, h, out),
    }
}

/// The chroma prediction of a block `w` (8, 4 or 2) wide and `h` high from `src`, with the
/// bilinear filter's `weights` (8-266): the twin of [`simd::chroma_bilinear`].
pub(crate) fn chroma_twin<S: Sample>(
    src: Src<'_, S>,
    weights: [u16; 4],
    (w, h): (usize, usize),
    out: &mut [S; 64],
) {
    match w {
        8 => bilinear::<S, 8>(src, weights, h, out),
        4 => bilinear::<S, 4>(src, weights, h, out),
        _ => bilinear::<S, 2>(src, weights, h, out),
    }
}

/// [`chroma_twin`] for a block `W` wide.
fn bilinear<S: Sample, const W: usize>(
    src: Src<'_, S>,
    weights: [u16; 4],
    h: usize,
    out: &mut [S; 64],
) {
    let w = weights.map(i32::from);
    for (r, o) in out.as_chunks_mut::<8>().0.iter_mut().take(h).enumerate() {
        let (top, below) = (row::<S, W>(src, r, 0), row::<S, W>(src, r + 1, 0));
        let (top_right, below_right) = (row::<S, W>(src, r, 1), row::<S, W>(src, r + 1, 1));
        let lanes = o
            .iter_mut()
            .zip(top)
            .zip(top_right)
            .zip(below)
            .zip(below_right);
        for ((((o, &a), &b), &c), &d) in lanes {
            let v = w[0] * a.int() + w[1] * b.int() + w[2] * c.int() + w[3] * d.int() + 32;
            *o = S::of(v >> 6);
        }
    }
}
