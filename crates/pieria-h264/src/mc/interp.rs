//! Fractional sample interpolation (ITU-T H.264, 8.4.2.2): luma at quarter samples through the
//! 6-tap filter, chroma at eighth samples bilinearly. A block's reference samples, with the
//! filter's reach around them, are read straight from the reference's lines where they lie
//! inside it and its planes are held whole; otherwise they are first copied into a window of
//! fixed stride, moved to the picture's nearest edge where they fall outside it (8-239, 8-240).
//! They are then filtered a row at a time ([`filters`], or vector code by [`simd`]): the 6-tap
//! filter's horizontal sums along a row, its vertical sums down six rows side by side, and the
//! centre samples from the horizontal sums kept unrounded in 16 bits.

use crate::sample::{Kernels, Sample};
use crate::simd;

mod filters;

use filters::integer;
pub(crate) use filters::{
    average_twin, centre_twin, chroma_twin, horizontal_twin, quarter_twin, vertical_twin,
};

/// The distance between rows of a window: room for 16 + 5 samples.
pub(crate) const STRIDE: usize = 24;

/// The rows of a luma window: 16 + 5.
pub(crate) const ROWS: usize = 21;

/// A block's reference samples, with the filter's reach around them: in `data`, the first
/// at `origin` and rows `stride` apart. They are the reference's own lines where they lie inside
/// it, or a window copied out of it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Src<'a, S = u8> {
    pub(crate) data: &'a [S],
    pub(crate) origin: usize,
    pub(crate) stride: usize,
}

impl<S> Src<'_, S> {
    /// Where the sample at row `r` and column `c` is in `data`.
    #[inline(always)]
    pub(crate) fn at(&self, r: usize, c: usize) -> usize {
        self.origin + r * self.stride + c
    }
}

impl<'a, S> Src<'a, S> {
    /// The rows from row `r` on, each from its column `c`.
    #[inline]
    pub(crate) fn lines(self, r: usize, c: usize) -> Lines<'a, S> {
        Lines {
            rest: self.data.get(self.at(r, c)..).unwrap_or_default(),
            stride: self.stride,
        }
    }
}

/// The rows of a block's reference samples from one of them on, each cut from the one before
/// a stride on, so a row costs one check of what is left.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Lines<'a, S = u8> {
    rest: &'a [S],
    stride: usize,
}

impl<'a, S> Lines<'a, S> {
    /// The next row's samples, as far as the data goes, and moves on to the row after; empty
    /// past the data's end.
    #[inline]
    pub(crate) fn row(&mut self) -> &'a [S] {
        let row = self.rest;
        self.rest = row.get(self.stride..).unwrap_or_default();
        row
    }
}

/// A reference plane held whole: its line `y` starts at `first + y * stride` of `data`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Whole<'a, S = u8> {
    pub(crate) data: &'a [S],
    pub(crate) first: usize,
    pub(crate) stride: usize,
}

impl<'a, S> Whole<'a, S> {
    /// The `w` x `h` samples from (`x0`, `y0`) of the plane of `size`, if they lie inside it
    /// and inside `data`, which may hold only the lines published so far.
    pub(crate) fn inside(
        self,
        (pw, ph): (usize, usize),
        (x0, y0): (isize, isize),
        (w, h): (usize, usize),
    ) -> Option<Src<'a, S>> {
        let (x0, y0) = (usize::try_from(x0).ok()?, usize::try_from(y0).ok()?);
        let origin = self.first + y0 * self.stride + x0;
        let held = h == 0 || origin + (h - 1) * self.stride + w <= self.data.len();
        (x0 + w <= pw && y0 + h <= ph && held).then_some(Src {
            data: self.data,
            origin,
            stride: self.stride,
        })
    }
}

/// The distance between rows of a prediction.
pub(crate) const PITCH: usize = 16;

/// Copies the `w` x `h` reference samples from (`x0`, `y0`) of a plane of `size`, whose line
/// `y` `lines` gives, into a window of [`STRIDE`], each coordinate outside the plane moved to
/// its edge.
#[inline(always)]
fn window<'a, S: Sample, const N: usize>(
    lines: impl Fn(usize) -> &'a [S],
    (pw, ph): (usize, usize),
    (x0, y0): (isize, isize),
    (w, h): (usize, usize),
    win: &mut [S; N],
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
            if let Some(src) = line.get(start..).and_then(<[S]>::first_chunk::<STRIDE>) {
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
            *d = line.get(x).copied().unwrap_or_default();
        }
    }
}

/// The prediction at a whole-sample vector (8-246, 8-266 at fraction 0) of a `W` x `h` block
/// whose samples at (`x0`, `y0`) lie inside the plane: its samples as they are, each row copied
/// straight from its line to `out` (rows `P` apart: 16 for luma, 8 for chroma), with no window
/// between. Where the plane is held whole, the rows are taken a stride at a time from the
/// block's first sample on, checked to be there once for the block; otherwise line by line.
/// Says whether it did, which it doesn't where the block reaches past the plane's edge.
#[inline(always)]
fn whole_samples_of<'a, S: Kernels, const W: usize, const P: usize, const N: usize>(
    (lines, whole): (&impl Fn(usize) -> &'a [S], Option<Whole<'a, S>>),
    size: (usize, usize),
    at: (isize, isize),
    h: usize,
    out: &mut [S; N],
) -> bool {
    let inside = whole.and_then(|p| p.inside(size, at, (W, h)));
    if let Some(src) = inside {
        return held_samples::<S, W, P>(src, h, out);
    }
    let (Ok(x0), Ok(y0)) = (usize::try_from(at.0), usize::try_from(at.1)) else {
        return false;
    };
    if x0 + W > size.0 || y0 + h > size.1 {
        return false;
    }
    for (r, row) in out.as_chunks_mut::<P>().0.iter_mut().take(h).enumerate() {
        let src = lines(y0 + r).get(x0..).and_then(<[S]>::first_chunk::<W>);
        match (row.first_chunk_mut::<W>(), src) {
            (Some(dst), Some(src)) => *dst = *src,
            _ => return false,
        }
    }
    true
}

/// [`whole_samples_of`] at 8 bits.
#[cfg(test)]
fn whole_samples<'a, const W: usize, const P: usize, const N: usize>(
    lines: (&impl Fn(usize) -> &'a [u8], Option<Whole<'a>>),
    size: (usize, usize),
    at: (isize, isize),
    h: usize,
    out: &mut [u8; N],
) -> bool {
    whole_samples_of::<u8, W, P, N>(lines, size, at, h, out)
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
    luma_lines((lines, None), size, at, mv, block, out);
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
    chroma_lines((lines, None), size, at, mv, block, out);
}

/// The luma prediction of a `w` x `h` block at (`x`, `y`) of a plane of `size`, whose line `y`
/// `lines` gives (and which is held whole as the second gives, if it is), moved by `mv`, in
/// quarter samples (8.4.2.2.1 and table 8-12), into `out` with rows [`PITCH`] apart.
pub(crate) fn luma_lines<'a, S: Kernels>(
    lines: (impl Fn(usize) -> &'a [S], Option<Whole<'a, S>>),
    size: (usize, usize),
    (x, y): (usize, usize),
    mv: [i32; 2],
    (w, h): (usize, usize),
    out: &mut [S; 256],
) {
    match w {
        16 => luma_w::<S, 16>(lines, size, (x, y), mv, h, out),
        8 => luma_w::<S, 8>(lines, size, (x, y), mv, h, out),
        _ => luma_w::<S, 4>(lines, size, (x, y), mv, h, out),
    }
}

/// [`luma_lines`] from a plane held whole, for a block whose samples all lie inside it with the
/// filter's reach around them, as nearly all do. Says whether they did; where they didn't,
/// `out` isn't written.
#[inline]
pub(crate) fn luma_held<S: Kernels>(
    plane: Whole<'_, S>,
    size: (usize, usize),
    (x, y): (usize, usize),
    mv: [i32; 2],
    (w, h): (usize, usize),
    out: &mut [S; 256],
) -> bool {
    let (xi, yi) = (
        x as isize + (mv[0] >> 2) as isize,
        y as isize + (mv[1] >> 2) as isize,
    );
    let quarters = (mv[0] & 3, mv[1] & 3);
    if quarters == (0, 0) {
        let Some(src) = plane.inside(size, (xi, yi), (w, h)) else {
            return false;
        };
        return match w {
            16 => held_samples::<S, 16, PITCH>(src, h, out),
            8 => held_samples::<S, 8, PITCH>(src, h, out),
            _ => held_samples::<S, 4, PITCH>(src, h, out),
        };
    }
    let Some(src) = plane.inside(size, (xi - 2, yi - 2), (w + 5, h + 5)) else {
        return false;
    };
    match w {
        16 => luma_filtered::<S, 16>(src, quarters, h, out),
        8 => luma_filtered::<S, 8>(src, quarters, h, out),
        _ => luma_filtered::<S, 4>(src, quarters, h, out),
    }
    true
}

/// [`chroma_lines`] of both components from planes held whole, for a block whose samples all lie
/// inside them, as [`luma_held`] takes a luma block's.
#[inline]
pub(crate) fn chroma_held<S: Kernels>(
    planes: [Whole<'_, S>; 2],
    size: (usize, usize),
    (x, y): (usize, usize),
    mv: [i32; 2],
    (w, h): (usize, usize),
    out: [&mut [S; 64]; 2],
) -> bool {
    let at = (
        x as isize + (mv[0] >> 3) as isize,
        y as isize + (mv[1] >> 3) as isize,
    );
    let (fx, fy) = ((mv[0] & 7) as u16, (mv[1] & 7) as u16);
    let whole = (fx, fy) == (0, 0);
    let reach = if whole { (w, h) } else { (w + 1, h + 1) };
    let [Some(cb), Some(cr)] = planes.map(|p| p.inside(size, at, reach)) else {
        return false;
    };
    let [to_cb, to_cr] = out;
    if whole {
        let copy = |src, out: &mut [S; 64]| match w {
            8 => held_samples::<S, 8, 8>(src, h, out),
            4 => held_samples::<S, 4, 8>(src, h, out),
            _ => held_samples::<S, 2, 8>(src, h, out),
        };
        return copy(cb, to_cb) && copy(cr, to_cr);
    }
    S::chroma_pair([cb, cr], (fx, fy), (w, h), [to_cb, to_cr]);
    true
}

/// The weights (8-266) of a chroma sample's four neighbours at eighths (`fx`, `fy`) of a sample.
#[inline(always)]
pub(crate) fn weights((fx, fy): (u16, u16)) -> [u16; 4] {
    [(8 - fx) * (8 - fy), fx * (8 - fy), (8 - fx) * fy, fx * fy]
}

/// Copies the `W` x `h` samples of `src` to `out`, whose rows are `P` apart, each row straight
/// from its line, taken a stride at a time. Says whether they were all there.
#[inline(always)]
fn held_samples<S: Sample, const W: usize, const P: usize>(
    src: Src<'_, S>,
    h: usize,
    out: &mut [S],
) -> bool {
    // A square block is copied through a window of the plane, its rows checked once.
    if h == W && simd::lift_of::<S, W, P>(out, src) {
        return true;
    }
    let mut rest = src.data.get(src.origin..).unwrap_or_default();
    for row in out.as_chunks_mut::<P>().0.iter_mut().take(h) {
        let (Some(dst), Some(from)) = (row.first_chunk_mut::<W>(), rest.first_chunk::<W>()) else {
            return false;
        };
        *dst = *from;
        rest = rest.get(src.stride..).unwrap_or_default();
    }
    true
}

/// [`luma_lines`] for a block `W` samples wide.
fn luma_w<'a, S: Kernels, const W: usize>(
    (lines, whole): (impl Fn(usize) -> &'a [S], Option<Whole<'a, S>>),
    size: (usize, usize),
    (x, y): (usize, usize),
    mv: [i32; 2],
    h: usize,
    out: &mut [S; 256],
) {
    let xi = x as isize + (mv[0] >> 2) as isize;
    let yi = y as isize + (mv[1] >> 2) as isize;
    let (fx, fy) = (mv[0] & 3, mv[1] & 3);
    if (fx, fy) == (0, 0)
        && whole_samples_of::<S, W, PITCH, 256>((&lines, whole), size, (xi, yi), h, out)
    {
        return;
    }
    let (at, reach) = ((xi - 2, yi - 2), (W + 5, h + 5));
    // The window is made (and zeroed) only where the reference's own lines won't do.
    let mut win = None;
    let src = match whole.and_then(|p| p.inside(size, at, reach)) {
        Some(src) => src,
        None => {
            let win = win.insert([S::default(); ROWS * STRIDE]);
            window(lines, size, at, reach, win);
            Src {
                data: win,
                origin: 0,
                stride: STRIDE,
            }
        }
    };
    luma_filtered::<S, W>(src, (fx, fy), h, out);
}

/// The luma prediction at quarter samples (`fx`, `fy`) (table 8-12) of the `W` x `h` block
/// whose reference samples, with two columns and rows before it and three after, are `src`.
#[inline(always)]
fn luma_filtered<S: Kernels, const W: usize>(
    src: Src<'_, S>,
    (fx, fy): (i32, i32),
    h: usize,
    out: &mut [S; 256],
) {
    match (fx, fy) {
        (0, 0) => integer::<S, W>(src, (2, 2), h, out),
        (2, 0) => S::luma_horizontal(src, 2, (W, h), out),
        (0, 2) => S::luma_vertical(src, 2, (W, h), out),
        (2, 2) => S::luma_centre(src, (W, h), out),
        _ => S::luma_quarter(src, (fx, fy), (W, h), out),
    }
}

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

/// The chroma prediction of a `w` x `h` chroma block at (`x`, `y`) of one chroma plane of
/// `size`, whose line `y` `lines` gives (and which is held whole as the second gives, if it is),
/// moved by `mv`, in eighth samples (8.4.2.2.2), into `out` with rows 8 apart.
pub(crate) fn chroma_lines<'a, S: Kernels>(
    lines: (impl Fn(usize) -> &'a [S], Option<Whole<'a, S>>),
    size: (usize, usize),
    (x, y): (usize, usize),
    mv: [i32; 2],
    (w, h): (usize, usize),
    out: &mut [S; 64],
) {
    match w {
        8 => chroma_w::<S, 8>(lines, size, (x, y), mv, h, out),
        4 => chroma_w::<S, 4>(lines, size, (x, y), mv, h, out),
        _ => chroma_w::<S, 2>(lines, size, (x, y), mv, h, out),
    }
}

/// [`chroma_lines`] for a block `W` samples wide.
fn chroma_w<'a, S: Kernels, const W: usize>(
    (lines, whole): (impl Fn(usize) -> &'a [S], Option<Whole<'a, S>>),
    size: (usize, usize),
    (x, y): (usize, usize),
    mv: [i32; 2],
    h: usize,
    out: &mut [S; 64],
) {
    let xi = x as isize + (mv[0] >> 3) as isize;
    let yi = y as isize + (mv[1] >> 3) as isize;
    let (fx, fy) = ((mv[0] & 7) as u16, (mv[1] & 7) as u16);
    if (fx, fy) == (0, 0)
        && whole_samples_of::<S, W, 8, 64>((&lines, whole), size, (xi, yi), h, out)
    {
        return;
    }
    let reach = (W + 1, h + 1);
    let mut win = None;
    let src = match whole.and_then(|p| p.inside(size, (xi, yi), reach)) {
        Some(src) => src,
        None => {
            let win = win.insert([S::default(); 9 * STRIDE]);
            window(lines, size, (xi, yi), reach, win);
            Src {
                data: win,
                origin: 0,
                stride: STRIDE,
            }
        }
    };
    S::chroma_bilinear(src, weights((fx, fy)), (W, h), out);
}

#[cfg(test)]
mod tests;
