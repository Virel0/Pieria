//! Fractional sample interpolation (ITU-T H.264, 8.4.2.2): luma at quarter samples through the
//! 6-tap filter, chroma at eighth samples bilinearly. Each block's reference samples are first
//! copied into a window of fixed stride, moved to the picture's nearest edge where they fall
//! outside it (8-239, 8-240), then filtered a row at a time: the 6-tap filter's horizontal
//! sums along a row, its vertical sums down six rows side by side, and the centre samples from
//! the horizontal sums kept unrounded in 16 bits, so the compiler can vectorize every loop.

/// The distance between rows of a window: room for 16 + 5 samples.
const STRIDE: usize = 24;

/// The rows of a luma window: 16 + 5.
const ROWS: usize = 21;

/// The distance between rows of a prediction.
pub(crate) const PITCH: usize = 16;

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

/// Copies the `w` x `h` reference samples from (`x0`, `y0`) of a plane of `size`, whose line
/// `y` `lines` gives, into a window of [`STRIDE`], each coordinate outside the plane moved to
/// its edge.
#[inline(always)]
fn window<'a, const N: usize>(
    lines: impl Fn(usize) -> &'a [u8],
    (pw, ph): (usize, usize),
    (x0, y0): (isize, isize),
    (w, h): (usize, usize),
    win: &mut [u8; N],
) {
    let (max_x, max_y) = (pw as isize - 1, ph as isize - 1);
    let inside = x0 >= 0 && x0 + w as isize <= pw as isize;
    for (r, row) in win
        .as_chunks_mut::<STRIDE>()
        .0
        .iter_mut()
        .take(h)
        .enumerate()
    {
        let y = (y0 + r as isize).clamp(0, max_y.max(0)) as usize;
        let line = lines(y);
        let start = x0.max(0) as usize;
        if inside {
            // A whole row of the window where the line has it, as one fixed-size copy (the
            // samples past `w` go unused), else just the `w` asked for.
            if let Some(src) = line.get(start..).and_then(<[u8]>::first_chunk::<STRIDE>) {
                *row = *src;
                continue;
            }
            if let (Some(dst), Some(src)) = (row.get_mut(..w), line.get(start..start + w)) {
                dst.copy_from_slice(src);
                continue;
            }
        }
        for (c, d) in row.iter_mut().take(w).enumerate() {
            let x = (x0 + c as isize).clamp(0, max_x.max(0)) as usize;
            *d = line.get(x).copied().unwrap_or(0);
        }
    }
}

/// The prediction at a whole-sample vector (8-246, 8-266 at fraction 0) of a `W` x `h` block
/// whose samples at (`x0`, `y0`) lie inside the plane: its samples as they are, each row copied
/// straight from its line to `out` (rows `N / 16` or `N / 8` apart for luma or chroma), with no
/// window between. Says whether it did, which it doesn't where the block reaches past the
/// plane's edge.
#[inline(always)]
fn whole_samples<'a, const W: usize, const N: usize>(
    lines: &impl Fn(usize) -> &'a [u8],
    (pw, ph): (usize, usize),
    (x0, y0): (isize, isize),
    h: usize,
    out: &mut [u8; N],
) -> bool {
    let (Ok(x0), Ok(y0)) = (usize::try_from(x0), usize::try_from(y0)) else {
        return false;
    };
    if x0 + W > pw || y0 + h > ph {
        return false;
    }
    let pitch = if N == 256 { PITCH } else { 8 };
    for (r, row) in out.chunks_exact_mut(pitch).take(h).enumerate() {
        let src = lines(y0 + r).get(x0..).and_then(<[u8]>::first_chunk::<W>);
        match (row.first_chunk_mut::<W>(), src) {
            (Some(dst), Some(src)) => *dst = *src,
            _ => return false,
        }
    }
    true
}

/// Row `r` of a window from column `c`, `W` samples.
#[inline(always)]
fn row<const W: usize>(win: &[u8], r: usize, c: usize) -> &[u8] {
    win.get(r * STRIDE + c..r * STRIDE + c + W)
        .unwrap_or_default()
}

/// Writes the half samples `b` (horizontal) of window rows `r0..r0 + h` into `out`.
fn horizontal<const W: usize>(win: &[u8; ROWS * STRIDE], r0: usize, h: usize, out: &mut [u8; 256]) {
    for (y, o) in out
        .as_chunks_mut::<PITCH>()
        .0
        .iter_mut()
        .take(h)
        .enumerate()
    {
        let r = r0 + y;
        let s = |c| row::<W>(win, r, c);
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

/// Writes the half samples `h` (vertical) of window columns `c0..c0 + W` into `out`, for `h`
/// rows.
fn vertical<const W: usize>(win: &[u8; ROWS * STRIDE], c0: usize, h: usize, out: &mut [u8; 256]) {
    for (y, o) in out
        .as_chunks_mut::<PITCH>()
        .0
        .iter_mut()
        .take(h)
        .enumerate()
    {
        let s = |k| row::<W>(win, y + k, c0);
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

/// Writes the centre half samples `j` (8-245) into `out`: the horizontal sums of every window
/// row, unrounded, then their vertical sums.
fn centre<const W: usize>(win: &[u8; ROWS * STRIDE], h: usize, out: &mut [u8; 256]) {
    let mut sums = [[0i16; 16]; ROWS];
    for (r, line) in sums.iter_mut().take(h + 5).enumerate() {
        let s = |c| row::<W>(win, r, c);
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

/// Writes the integer samples of window rows from `r0` and columns from `c0` into `out`.
fn integer<const W: usize>(
    win: &[u8; ROWS * STRIDE],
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
            o.copy_from_slice(row::<W>(win, r0 + y, c0));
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

/// [`luma_lines`] from a plane held whole, its rows its width apart.
#[cfg(test)]
pub(crate) fn luma(
    plane: &[u8],
    size: (usize, usize),
    at: (usize, usize),
    mv: [i32; 2],
    block: (usize, usize),
    out: &mut [u8; 256],
) {
    let lines = |y: usize| plane.get(y * size.0..(y + 1) * size.0).unwrap_or_default();
    luma_lines(lines, size, at, mv, block, out);
}

/// [`chroma_lines`] from a plane held whole, its rows its width apart.
#[cfg(test)]
pub(crate) fn chroma(
    plane: &[u8],
    size: (usize, usize),
    at: (usize, usize),
    mv: [i32; 2],
    block: (usize, usize),
    out: &mut [u8; 64],
) {
    let lines = |y: usize| plane.get(y * size.0..(y + 1) * size.0).unwrap_or_default();
    chroma_lines(lines, size, at, mv, block, out);
}

/// The luma prediction of a `w` x `h` block at (`x`, `y`) of a plane of `size`, whose line `y`
/// `lines` gives, moved by `mv`, in quarter samples (8.4.2.2.1 and table 8-12), into `out`
/// with rows [`PITCH`] apart.
pub(crate) fn luma_lines<'a>(
    lines: impl Fn(usize) -> &'a [u8],
    size: (usize, usize),
    (x, y): (usize, usize),
    mv: [i32; 2],
    (w, h): (usize, usize),
    out: &mut [u8; 256],
) {
    match w {
        16 => luma_w::<16>(lines, size, (x, y), mv, h, out),
        8 => luma_w::<8>(lines, size, (x, y), mv, h, out),
        _ => luma_w::<4>(lines, size, (x, y), mv, h, out),
    }
}

/// [`luma_lines`] for a block `W` samples wide.
fn luma_w<'a, const W: usize>(
    lines: impl Fn(usize) -> &'a [u8],
    size: (usize, usize),
    (x, y): (usize, usize),
    mv: [i32; 2],
    h: usize,
    out: &mut [u8; 256],
) {
    let xi = x as isize + (mv[0] >> 2) as isize;
    let yi = y as isize + (mv[1] >> 2) as isize;
    let (fx, fy) = (mv[0] & 3, mv[1] & 3);
    if (fx, fy) == (0, 0) && whole_samples::<W, 256>(&lines, size, (xi, yi), h, out) {
        return;
    }
    let mut win = [0u8; ROWS * STRIDE];
    window(lines, size, (xi - 2, yi - 2), (W + 5, h + 5), &mut win);
    let mut other = [0u8; 256];
    match (fx, fy) {
        (0, 0) => integer::<W>(&win, (2, 2), h, out),
        (_, 0) => {
            horizontal::<W>(&win, 2, h, out);
            if fx != 2 {
                integer::<W>(&win, (2 + usize::from(fx == 3), 2), h, &mut other);
                average::<W>(out, &other, h);
            }
        }
        (0, _) => {
            vertical::<W>(&win, 2, h, out);
            if fy != 2 {
                integer::<W>(&win, (2, 2 + usize::from(fy == 3)), h, &mut other);
                average::<W>(out, &other, h);
            }
        }
        (2, _) => {
            centre::<W>(&win, h, out);
            if fy != 2 {
                horizontal::<W>(&win, 2 + usize::from(fy == 3), h, &mut other);
                average::<W>(out, &other, h);
            }
        }
        (_, 2) => {
            centre::<W>(&win, h, out);
            vertical::<W>(&win, 2 + usize::from(fx == 3), h, &mut other);
            average::<W>(out, &other, h);
        }
        _ => {
            horizontal::<W>(&win, 2 + usize::from(fy == 3), h, out);
            vertical::<W>(&win, 2 + usize::from(fx == 3), h, &mut other);
            average::<W>(out, &other, h);
        }
    }
}

/// The chroma prediction of a `w` x `h` chroma block at (`x`, `y`) of one chroma plane of
/// `size`, whose line `y` `lines` gives, moved by `mv`, in eighth samples (8.4.2.2.2), into
/// `out` with rows 8 apart.
pub(crate) fn chroma_lines<'a>(
    lines: impl Fn(usize) -> &'a [u8],
    size: (usize, usize),
    (x, y): (usize, usize),
    mv: [i32; 2],
    (w, h): (usize, usize),
    out: &mut [u8; 64],
) {
    match w {
        8 => chroma_w::<8>(lines, size, (x, y), mv, h, out),
        4 => chroma_w::<4>(lines, size, (x, y), mv, h, out),
        _ => chroma_w::<2>(lines, size, (x, y), mv, h, out),
    }
}

/// [`chroma_lines`] for a block `W` samples wide.
fn chroma_w<'a, const W: usize>(
    lines: impl Fn(usize) -> &'a [u8],
    size: (usize, usize),
    (x, y): (usize, usize),
    mv: [i32; 2],
    h: usize,
    out: &mut [u8; 64],
) {
    let xi = x as isize + (mv[0] >> 3) as isize;
    let yi = y as isize + (mv[1] >> 3) as isize;
    let (fx, fy) = ((mv[0] & 7) as u16, (mv[1] & 7) as u16);
    if (fx, fy) == (0, 0) && whole_samples::<W, 64>(&lines, size, (xi, yi), h, out) {
        return;
    }
    let mut win = [0u8; 9 * STRIDE];
    window(lines, size, (xi, yi), (W + 1, h + 1), &mut win);
    let weights = [(8 - fx) * (8 - fy), fx * (8 - fy), (8 - fx) * fy, fx * fy];
    for (r, o) in out.as_chunks_mut::<8>().0.iter_mut().take(h).enumerate() {
        let (top, below) = (row::<W>(&win, r, 0), row::<W>(&win, r + 1, 0));
        let (top_right, below_right) = (row::<W>(&win, r, 1), row::<W>(&win, r + 1, 1));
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

#[cfg(test)]
mod tests;
