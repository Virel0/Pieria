//! The interpolation filters in plain Rust, a row at a time from a block's reference samples
//! ([`Src`]), each loop's rows side by side so the compiler can vectorize them: what processors
//! without vector code run, and the twins the `simd` module's filters are compared with.

use super::{PITCH, ROWS, Src};

/// A 6-tap filter's sum (8-241) of six samples.
#[inline(always)]
fn tap(a: i16, b: i16, c: i16, d: i16, e: i16, f: i16) -> i16 {
    a - 5 * b + 20 * c + 20 * d - 5 * e + f
}

/// A half sample from its 6-tap sum (8-243): rounded, then clipped to 8 bits.
#[inline(always)]
fn half(sum: i16) -> u8 {
    ((sum + 16) >> 5).clamp(0, 255) as u8
}

/// The mean of two samples, rounded up (8-250 and on).
#[inline(always)]
fn mean(a: u8, b: u8) -> u8 {
    ((u16::from(a) + u16::from(b) + 1) >> 1) as u8
}

/// Row `r` of `src` from column `c`, `W` samples; none where they aren't there, which no
/// caller asks for.
#[inline(always)]
fn row<const W: usize>(src: Src<'_>, r: usize, c: usize) -> &[u8] {
    let at = src.at(r, c);
    src.data.get(at..at + W).unwrap_or_default()
}

/// Writes the half samples `b` (horizontal) of rows `r0..r0 + h` of `src` into `out`.
fn horizontal<const W: usize>(src: Src<'_>, r0: usize, h: usize, out: &mut [u8; 256]) {
    for (y, o) in out
        .as_chunks_mut::<PITCH>()
        .0
        .iter_mut()
        .take(h)
        .enumerate()
    {
        let r = r0 + y;
        let s = |c| row::<W>(src, r, c);
        let lanes = o
            .iter_mut()
            .zip(s(0))
            .zip(s(1))
            .zip(s(2))
            .zip(s(3))
            .zip(s(4))
            .zip(s(5));
        for ((((((o, &a), &b), &c), &d), &e), &f) in lanes {
            let v = [a, b, c, d, e, f].map(i16::from);
            *o = half(tap(v[0], v[1], v[2], v[3], v[4], v[5]));
        }
    }
}

/// Writes the half samples `h` (vertical) of columns `c0..c0 + W` of `src` into `out`, for `h`
/// rows.
fn vertical<const W: usize>(src: Src<'_>, c0: usize, h: usize, out: &mut [u8; 256]) {
    for (y, o) in out
        .as_chunks_mut::<PITCH>()
        .0
        .iter_mut()
        .take(h)
        .enumerate()
    {
        let s = |k| row::<W>(src, y + k, c0);
        let lanes = o
            .iter_mut()
            .zip(s(0))
            .zip(s(1))
            .zip(s(2))
            .zip(s(3))
            .zip(s(4))
            .zip(s(5));
        for ((((((o, &a), &b), &c), &d), &e), &f) in lanes {
            let v = [a, b, c, d, e, f].map(i16::from);
            *o = half(tap(v[0], v[1], v[2], v[3], v[4], v[5]));
        }
    }
}

/// Writes the centre half samples `j` (8-245) into `out`: the horizontal sums of every row of
/// `src`, unrounded, then their vertical sums.
fn centre<const W: usize>(src: Src<'_>, h: usize, out: &mut [u8; 256]) {
    let mut sums = [[0i16; 16]; ROWS];
    for (r, line) in sums.iter_mut().take(h + 5).enumerate() {
        let s = |c| row::<W>(src, r, c);
        let lanes = line
            .iter_mut()
            .zip(s(0))
            .zip(s(1))
            .zip(s(2))
            .zip(s(3))
            .zip(s(4))
            .zip(s(5));
        for ((((((o, &a), &b), &c), &d), &e), &f) in lanes {
            let v = [a, b, c, d, e, f].map(i16::from);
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
            let v = [a, b, c, d, e, f].map(i32::from);
            let sum = v[0] - 5 * v[1] + 20 * v[2] + 20 * v[3] - 5 * v[4] + v[5];
            *o = ((sum + 512) >> 10).clamp(0, 255) as u8;
        }
    }
}

/// Writes the integer samples of rows from `r0` and columns from `c0` of `src` into `out`.
pub(super) fn integer<const W: usize>(
    src: Src<'_>,
    (c0, r0): (usize, usize),
    h: usize,
    out: &mut [u8; 256],
) {
    for (y, o) in out
        .as_chunks_mut::<PITCH>()
        .0
        .iter_mut()
        .take(h)
        .enumerate()
    {
        if let Some(o) = o.get_mut(..W) {
            o.copy_from_slice(row::<W>(src, r0 + y, c0));
        }
    }
}

/// Replaces each sample of `out` by its mean with the same sample of `other`.
fn average<const W: usize>(out: &mut [u8; 256], other: &[u8; 256], h: usize) {
    for (o, p) in out
        .as_chunks_mut::<PITCH>()
        .0
        .iter_mut()
        .zip(other.as_chunks::<PITCH>().0.iter())
        .take(h)
    {
        for (o, &p) in o.iter_mut().zip(p).take(W) {
            *o = mean(*o, p);
        }
    }
}

/// [`horizontal`] for a block `w` (16, 8 or 4) wide: the twin of [`simd::luma_horizontal`].
pub(crate) fn horizontal_twin(
    src: Src<'_>,
    r0: usize,
    (w, h): (usize, usize),
    out: &mut [u8; 256],
) {
    match w {
        16 => horizontal::<16>(src, r0, h, out),
        8 => horizontal::<8>(src, r0, h, out),
        _ => horizontal::<4>(src, r0, h, out),
    }
}

/// [`vertical`] for a block `w` wide: the twin of [`simd::luma_vertical`].
pub(crate) fn vertical_twin(src: Src<'_>, c0: usize, (w, h): (usize, usize), out: &mut [u8; 256]) {
    match w {
        16 => vertical::<16>(src, c0, h, out),
        8 => vertical::<8>(src, c0, h, out),
        _ => vertical::<4>(src, c0, h, out),
    }
}

/// [`centre`] for a block `w` wide: the twin of [`simd::luma_centre`].
pub(crate) fn centre_twin(src: Src<'_>, (w, h): (usize, usize), out: &mut [u8; 256]) {
    match w {
        16 => centre::<16>(src, h, out),
        8 => centre::<8>(src, h, out),
        _ => centre::<4>(src, h, out),
    }
}

/// [`average`] for a block `w` wide: the twin of [`simd::average`].
pub(crate) fn average_twin(out: &mut [u8; 256], other: &[u8; 256], (w, h): (usize, usize)) {
    match w {
        16 => average::<16>(out, other, h),
        8 => average::<8>(out, other, h),
        _ => average::<4>(out, other, h),
    }
}

/// The chroma prediction of a block `w` (8, 4 or 2) wide and `h` high from `src`, with the
/// bilinear filter's `weights` (8-266): the twin of [`simd::chroma_bilinear`].
pub(crate) fn chroma_twin(
    src: Src<'_>,
    weights: [u16; 4],
    (w, h): (usize, usize),
    out: &mut [u8; 64],
) {
    match w {
        8 => bilinear::<8>(src, weights, h, out),
        4 => bilinear::<4>(src, weights, h, out),
        _ => bilinear::<2>(src, weights, h, out),
    }
}

/// [`chroma_twin`] for a block `W` wide.
fn bilinear<const W: usize>(src: Src<'_>, weights: [u16; 4], h: usize, out: &mut [u8; 64]) {
    for (r, o) in out.as_chunks_mut::<8>().0.iter_mut().take(h).enumerate() {
        let (top, below) = (row::<W>(src, r, 0), row::<W>(src, r + 1, 0));
        let (top_right, below_right) = (row::<W>(src, r, 1), row::<W>(src, r + 1, 1));
        let lanes = o
            .iter_mut()
            .zip(top)
            .zip(top_right)
            .zip(below)
            .zip(below_right);
        for ((((o, &a), &b), &c), &d) in lanes {
            let v = weights[0] * u16::from(a)
                + weights[1] * u16::from(b)
                + weights[2] * u16::from(c)
                + weights[3] * u16::from(d)
                + 32;
            *o = (v >> 6) as u8;
        }
    }
}

/// Whether `n` rows of `w` samples, `stride` apart from `first`, lie within `len` samples
/// with no two sharing a sample: what a window of a plane asks, worked out apart for the
/// twins.
fn rows_fit(len: usize, (first, stride): (usize, usize), (w, n): (usize, usize)) -> bool {
    let end = n
        .checked_sub(1)
        .and_then(|n| n.checked_mul(stride))
        .and_then(|n| n.checked_add(first))
        .and_then(|n| n.checked_add(w));
    stride >= w && end.is_some_and(|end| end <= len)
}

/// Writes the `W` by `W` block of the prediction `p`, whose rows are `P` apart, over the
/// rows of `plane` from `first`, `stride` apart, each sample by its index, or where
/// `with_mean` its mean with the sample there.
fn place<const W: usize, const P: usize>(
    plane: &mut [u8],
    (first, stride): (usize, usize),
    p: &[u8],
    with_mean: bool,
) {
    for r in 0..W {
        for c in 0..W {
            let s = p.get(r * P + c).copied().unwrap_or(0);
            if let Some(d) = plane.get_mut(first + r * stride + c) {
                *d = if with_mean { mean(*d, s) } else { s };
            }
        }
    }
}

/// [`simd::luma_to`] in plain Rust: the same asked first, then the prediction made as
/// [`super::luma_lines`] makes one, from the twins, and written a sample at a time. Its twin.
pub(crate) fn luma_to_twin<const W: usize, const RW: usize, const N: usize>(
    plane: &mut [u8],
    to: (usize, usize),
    src: Src<'_>,
    (fx, fy): (u8, u8),
    with_mean: bool,
) -> bool {
    let fits = rows_fit(src.data.len(), (src.origin, src.stride), (RW, N))
        && rows_fit(plane.len(), to, (W, W));
    if !fits || RW < W + 5 || N < W + 5 || (with_mean && (fx & 1 != 0 || fy & 1 != 0)) {
        return false;
    }
    let (mut out, mut other) = ([0u8; 256], [0u8; 256]);
    let (qx, qy) = (2 + usize::from(fx == 3), 2 + usize::from(fy == 3));
    // Which two samples a quarter sample is the mean of (table 8-12); one alone otherwise.
    match (fx, fy) {
        (0, 0) => integer::<W>(src, (2, 2), W, &mut out),
        (_, 0) => horizontal::<W>(src, 2, W, &mut out),
        (0, _) => vertical::<W>(src, 2, W, &mut out),
        (2, _) | (_, 2) => centre::<W>(src, W, &mut out),
        _ => horizontal::<W>(src, qy, W, &mut out),
    }
    let second = match (fx, fy) {
        (0 | 2, 0 | 2) => false,
        (_, 0) => {
            integer::<W>(src, (qx, 2), W, &mut other);
            true
        }
        (0, _) => {
            integer::<W>(src, (2, qy), W, &mut other);
            true
        }
        (2, _) => {
            horizontal::<W>(src, qy, W, &mut other);
            true
        }
        _ => {
            vertical::<W>(src, qx, W, &mut other);
            true
        }
    };
    if second {
        average::<W>(&mut out, &other, W);
    }
    place::<W, PITCH>(plane, to, &out, with_mean);
    true
}

/// [`simd::chroma_to`] in plain Rust: the same asked first, then the prediction made by
/// [`chroma_twin`]'s loop and written a sample at a time. Its twin.
pub(crate) fn chroma_to_twin<const W: usize, const RW: usize, const N: usize>(
    plane: &mut [u8],
    to: (usize, usize),
    src: Src<'_>,
    weights: [u16; 4],
    with_mean: bool,
) -> bool {
    let fits = rows_fit(src.data.len(), (src.origin, src.stride), (RW, N))
        && rows_fit(plane.len(), to, (W, W));
    if !fits || RW < W + 1 || N < W + 1 {
        return false;
    }
    let mut out = [0u8; 64];
    bilinear::<W>(src, weights, W, &mut out);
    place::<W, 8>(plane, to, &out, with_mean);
    true
}
