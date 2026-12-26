//! Where samples are kept: the source picture, the strips a picture is reconstructed in, a
//! macroblock row each, and the window of a reference picture's lines a row predicts from.
//!
//! A strip is one row's alone while it is made, and is read by other pictures only once
//! nothing changes it any more. That is why the pictures in work share no plane, and why this
//! needs no `unsafe`. The deblocking filter changes up to three luma lines and one chroma line above a
//! macroblock row, so a strip holds the four luma lines (two chroma lines) above its row in
//! place of its row's own last ones, which the next strip holds.

use crate::intra::{Around, Edges};
use crate::pixels::sad_within;

/// Luma lines a strip holds above its row's, and chroma lines.
pub(crate) const LIFT: usize = 4;
pub(crate) const LIFT_C: usize = 2;

/// Samples a window holds left and right of the picture, and chroma samples.
pub(crate) const PAD: usize = 32;
const PAD_C: usize = PAD / 2;

/// The macroblock row `row` of a picture, reconstructed: its planes `16 · columns` and
/// `8 · columns` samples wide, with [`PAD`] samples (`PAD / 2` of chroma) past both ends, which
/// repeat the line's first and last once [`Strip::finish`] has run.
#[derive(Debug, Default)]
pub(crate) struct Strip {
    /// Lines `16 · row − 4` to `16 · row + 15`: the first four, the next strip's until its row is
    /// deblocked, mean nothing in row 0.
    pub(crate) y: Vec<u8>,
    /// Lines `8 · row − 2` to `8 · row + 7` of Cb and Cr.
    pub(crate) c: [Vec<u8>; 2],
    /// Samples from a luma line to the next, twice those of a chroma line.
    pub(crate) stride: usize,
}

impl Strip {
    /// A strip for `columns` macroblocks, its samples 0.
    pub(crate) fn new(columns: usize) -> Self {
        let stride = 16 * columns + 2 * PAD;
        let chroma = || vec![0; stride / 2 * (8 + LIFT_C)];
        Self {
            y: vec![0; stride * (16 + LIFT)],
            c: [chroma(), chroma()],
            stride,
        }
    }

    /// Puts macroblock `column`'s samples in place.
    pub(crate) fn put(&mut self, column: usize, y: &[[u8; 16]; 16], c: [&[[u8; 8]; 8]; 2]) {
        put(&mut self.y, self.stride, (PAD + 16 * column, LIFT), y);
        for (plane, block) in self.c.iter_mut().zip(c) {
            let at = (PAD_C + 8 * column, LIFT_C);
            put(plane, self.stride / 2, at, block);
        }
    }

    /// Repeats each line's first and last samples past its ends, its samples being final.
    pub(crate) fn finish(&mut self) {
        let [u, v] = &mut self.c;
        for (plane, pad) in [(&mut self.y, PAD), (u, PAD_C), (v, PAD_C)] {
            for line in plane.chunks_exact_mut(self.stride * pad / PAD) {
                let (before, line) = line.split_at_mut(pad);
                let (inside, after) = line.split_at_mut(line.len() - pad);
                if let (Some(&first), Some(&last)) = (inside.first(), inside.last()) {
                    before.fill(first);
                    after.fill(last);
                }
            }
        }
    }
}

/// Writes `block` at column `x`, line `y` of `plane`, with `stride` samples to a line.
#[inline(always)]
fn put<const N: usize>(
    plane: &mut [u8],
    stride: usize,
    (x, y): (usize, usize),
    block: &[[u8; N]; N],
) {
    for (i, row) in block.iter().enumerate() {
        let line = plane.get_mut((y + i) * stride + x..);
        if let Some(into) = line.and_then(<[u8]>::first_chunk_mut::<N>) {
            *into = *row;
        }
    }
}

/// A picture to encode, as NV12, its lines without padding.
#[derive(Debug, Default)]
pub(crate) struct Source {
    pub(crate) y: Vec<u8>,
    pub(crate) c: Vec<u8>,
    pub(crate) width: usize,
}

/// A macroblock's samples: luma, then Cb and Cr.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Samples {
    pub(crate) y: [[u8; 16]; 16],
    pub(crate) c: [[[u8; 8]; 8]; 2],
}

impl Source {
    /// The luma of macroblock (`column`, `row`), as [`Source::macroblock`] has it.
    pub(crate) fn luma(&self, column: usize, row: usize) -> [[u8; 16]; 16] {
        clipped::<16>(&self.y, self.width, 16 * column, 16 * row, 1)
    }

    /// Macroblock (`column`, `row`), its samples past the picture's edges repeating the last
    /// ones inside.
    pub(crate) fn macroblock(&self, column: usize, row: usize) -> Samples {
        let y = self.luma(column, row);
        let pairs = clipped::<16>(&self.c, self.width, 16 * column, 8 * row, 2);
        let mut c = [[[0; 8]; 8]; 2];
        let [u, v] = &mut c;
        for ((pairs, u), v) in pairs.iter().zip(u).zip(v) {
            let mut wide = [0u16; 8];
            for (wide, &pair) in wide.iter_mut().zip(pairs.as_chunks::<2>().0) {
                *wide = u16::from_le_bytes(pair);
            }
            *u = wide.map(|pair| pair as u8);
            *v = wide.map(|pair| (pair >> 8) as u8);
        }
        Samples { y, c }
    }
}

/// `N` lines of 16 bytes from column `x`, line `y` of `plane`, past its edges repeating the
/// last `unit` bytes of a line and the last line.
#[inline(always)]
fn clipped<const N: usize>(
    plane: &[u8],
    width: usize,
    x: usize,
    y: usize,
    unit: usize,
) -> [[u8; 16]; N] {
    let lines = (plane.len() / width.max(1)).max(1);
    let mut out = [[0; 16]; N];
    for (i, out) in out.iter_mut().enumerate() {
        let start = (y + i).min(lines - 1) * width;
        let line = plane.get(start..start + width).unwrap_or_default();
        if let Some(whole) = line.get(x..x + 16) {
            out.copy_from_slice(whole);
            continue;
        }
        for (i, out) in out.iter_mut().enumerate() {
            let at = x + i;
            let at = if at < width {
                at
            } else {
                width - unit + i % unit
            };
            *out = line.get(at).copied().unwrap_or(0);
        }
    }
    out
}

/// The lines of a reference picture a macroblock row may predict from, in the picture's own
/// strips, its first and last ones standing for those past the top and bottom.
#[derive(Debug, Default)]
pub(crate) struct Window<'s> {
    y: Vec<&'s [u8]>,
    c: [Vec<&'s [u8]>; 2],
    /// The picture's line the first of `y` is, even; half of it for `c`.
    top: isize,
}

impl<'s> Window<'s> {
    /// The luma lines from `top`, which is even, up to `end`, and the chroma lines beside them,
    /// of the picture whose strips are `strip(row)` for the `rows` of them.
    pub(crate) fn new(
        (top, end): (isize, isize),
        rows: usize,
        strip: impl Fn(usize) -> Option<&'s Strip>,
    ) -> Self {
        let plane = |of: fn(&Strip) -> &[u8], half: usize| {
            let (side, lift) = (16 / half, LIFT / half);
            let lines = top / half as isize..end / half as isize;
            let line = |line: isize| {
                let line = line.clamp(0, (rows * side) as isize - 1) as usize;
                let row = ((line + lift) / side).min(rows - 1);
                let strip = strip(row)?;
                let stride = strip.stride / half;
                let start = (line + lift - row * side) * stride;
                of(strip).get(start..start + stride)
            };
            lines.map(|n| line(n).unwrap_or_default()).collect()
        };
        Self {
            y: plane(|s| &s.y, 1),
            c: [plane(|s| &s.c[0], 2), plane(|s| &s.c[1], 2)],
            top,
        }
    }

    /// The `W` × `H` luma samples from the picture's column `x`, line `y` on; `None` for a place
    /// not held.
    #[inline(always)]
    pub(crate) fn luma<const W: usize, const H: usize>(
        &self,
        x: isize,
        y: isize,
    ) -> Option<[&'s [u8; W]; H]> {
        block(&self.y, x + PAD as isize, y - self.top)
    }

    /// The luma samples from the picture's column `x`, line `y` on, as far as they are held; none
    /// for a place that isn't.
    #[inline(always)]
    pub(crate) fn luma_line(&self, x: isize, y: isize) -> &'s [u8] {
        tail(&self.y, x + PAD as isize, y - self.top)
    }

    /// The sum of absolute differences of `block` and the picture's samples from (`x`, `y`) on, or
    /// `limit` or more where it is no less; `u32::MAX` for a place not held.
    #[inline(always)]
    pub(crate) fn sad<const W: usize, const H: usize>(
        &self,
        block: &[[u8; W]; H],
        (x, y): (isize, isize),
        limit: u32,
    ) -> u32 {
        let place = usize::try_from(x + PAD as isize).ok();
        let place = place.zip(usize::try_from(y - self.top).ok());
        let held = place.and_then(|(x, y)| {
            let lines = self.y.get(y..)?.first_chunk::<H>()?;
            Some((lines, x))
        });
        held.map_or(u32::MAX, |(lines, x)| sad_within(block, lines, x, limit))
    }

    /// The samples of Cb (0) or Cr (1) from column `x` of line `y` of its plane on; none for a
    /// place not held.
    #[inline(always)]
    pub(crate) fn chroma(&self, plane: usize, x: isize, y: isize) -> &'s [u8] {
        let lines = self.c.get(plane).map_or(&[][..], Vec::as_slice);
        tail(lines, x + PAD_C as isize, y - self.top / 2)
    }
}

/// The samples from column `x` of line `y` of `lines` on.
#[inline(always)]
fn tail<'s>(lines: &[&'s [u8]], x: isize, y: isize) -> &'s [u8] {
    let place = usize::try_from(x).ok().zip(usize::try_from(y).ok());
    let line = place.and_then(|(x, y)| lines.get(y)?.get(x..));
    line.unwrap_or_default()
}

/// The block at column `x` of line `y` of `lines`, by rows.
#[inline(always)]
fn block<'s, const W: usize, const H: usize>(
    lines: &[&'s [u8]],
    x: isize,
    y: isize,
) -> Option<[&'s [u8; W]; H]> {
    let (x, y) = (usize::try_from(x).ok()?, usize::try_from(y).ok()?);
    let lines = lines.get(y..)?.first_chunk::<H>()?;
    let mut out = [&[0; W]; H];
    for (out, line) in out.iter_mut().zip(lines) {
        *out = line.get(x..)?.first_chunk()?;
    }
    Some(out)
}

/// Where the macroblock starts in a [`Bench`]'s lines, and lines above it.
const LEFT: usize = 8;
const ABOVE: usize = 1;

/// A luma macroblock being reconstructed, with the samples around it that its blocks predict
/// from: the line above from one sample before it to eight past it, and the column to its left.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Bench([[u8; 32]; 17]);

impl Bench {
    /// A macroblock with those samples around it, `above_right` being the eight past its end.
    pub(crate) fn new(p: &Around<16, 16>, above_right: [u8; 8]) -> Self {
        let mut lines = [[0; 32]; 17];
        let [first, rest @ ..] = &mut lines;
        if let Some((before, after)) = first.split_first_chunk_mut::<LEFT>()
            && let Some((top, right)) = after.split_first_chunk_mut::<16>()
        {
            let [.., corner] = before;
            (*corner, *top) = (p.corner, p.top);
            right.copy_from_slice(&above_right);
        }
        for (line, &v) in rest.iter_mut().zip(&p.left) {
            if let Some(s) = line.get_mut(LEFT - 1) {
                *s = v;
            }
        }
        Self(lines)
    }

    /// The `N`-square block whose first sample is at (`x`, `y`) of the macroblock.
    #[inline(always)]
    pub(crate) fn block<const N: usize>(&self, x: usize, y: usize) -> [[u8; N]; N] {
        let lines = self.0.get(ABOVE + y..).unwrap_or_default();
        let mut out = [[0; N]; N];
        for (out, line) in out.iter_mut().zip(lines) {
            if let Some(s) = line.get(LEFT + x..).and_then(<[u8]>::first_chunk::<N>) {
                *out = *s;
            }
        }
        out
    }

    /// Puts `block` at (`x`, `y`) of the macroblock.
    #[inline(always)]
    pub(crate) fn put<const N: usize>(&mut self, x: usize, y: usize, block: &[[u8; N]; N]) {
        let lines = self.0.get_mut(ABOVE + y..).unwrap_or_default();
        for (line, row) in lines.iter_mut().zip(block) {
            if let Some(s) = line
                .get_mut(LEFT + x..)
                .and_then(<[u8]>::first_chunk_mut::<N>)
            {
                *s = *row;
            }
        }
    }

    /// The samples around the `N`-square block at (`x`, `y`), `T` of them above it, twice `N`:
    /// those that `edges` says are there, the ones above and right standing for its last above
    /// where they are not (8.3.1.2 and 8.3.2.2).
    #[inline(always)]
    pub(crate) fn around<const T: usize, const N: usize>(
        &self,
        (x, y): (usize, usize),
        edges: Edges,
    ) -> Around<T, N> {
        let line = self.0.get(y).copied().unwrap_or([0; 32]);
        let mut top = [0; T];
        if let Some(s) = line.get(LEFT + x..).and_then(<[u8]>::first_chunk::<T>) {
            top = *s;
        }
        if !edges.top_right {
            let (known, past) = top.split_at_mut(N);
            past.fill(known.last().copied().unwrap_or(0));
        }
        let mut left = [0; N];
        for (l, line) in left.iter_mut().zip(self.0.iter().skip(ABOVE + y)) {
            *l = line.get(LEFT + x - 1).copied().unwrap_or(0);
        }
        Around {
            top,
            left,
            corner: line.get(LEFT + x - 1).copied().unwrap_or(0),
            edges,
        }
    }
}

/// Strip `row` of a picture `columns` macroblocks wide whose sample at column `x`, line `y` of
/// plane `p` is `of(p, x, y)`.
#[cfg(test)]
pub(crate) fn strip_of(
    columns: usize,
    row: usize,
    of: impl Fn(usize, usize, isize) -> u8,
) -> Strip {
    let mut strip = Strip::new(columns);
    let stride = strip.stride;
    let [u, v] = &mut strip.c;
    for (p, plane) in [&mut strip.y, u, v].into_iter().enumerate() {
        let half = if p == 0 { 1 } else { 2 };
        for (line, samples) in plane.chunks_exact_mut(stride / half).enumerate() {
            let y = (16 * row + line * half) as isize - LIFT as isize;
            let inside = samples.iter_mut().skip(PAD / half);
            for (x, s) in inside.take(16 * columns / half).enumerate() {
                *s = of(p, x, y / half as isize);
            }
        }
    }
    strip.finish();
    strip
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_repeats_the_pictures_edges() {
        // Three strips of a 32 × 48 picture whose samples say where they are.
        let sample = |x: usize, y: usize| (3 * x + 5 * y) as u8;
        let strips: Vec<Strip> = (0..3)
            .map(|row| {
                strip_of(2, row, |p, x, y| {
                    sample(x, y.max(0) as usize) ^ p.saturating_sub(1) as u8
                })
            })
            .collect();
        let w = Window::new((-10, 60), 3, |row| strips.get(row));
        for y in -10..60isize {
            for x in -32..64isize {
                let inside = sample(x.clamp(0, 31) as usize, y.clamp(0, 47) as usize);
                assert_eq!(w.luma::<1, 1>(x, y), Some([&[inside]]), "({x}, {y})");
            }
        }
        for y in -5..30isize {
            for x in -16..32isize {
                let inside = sample(x.clamp(0, 15) as usize, y.clamp(0, 23) as usize);
                assert_eq!(w.chroma(0, x, y)[0], inside);
                assert_eq!(w.chroma(1, x, y)[0], inside ^ 1);
            }
        }
        assert_eq!(
            (w.luma::<1, 1>(-33, 0), w.luma::<1, 2>(0, 59)),
            (None, None)
        );
        assert_eq!(w.luma::<16, 1>(49, 0), None);
    }

    #[test]
    fn source_macroblocks_repeat_the_last_samples() {
        let (width, height) = (18, 20);
        let y: Vec<u8> = (0..width * height).map(|i| (i * 7 % 251) as u8).collect();
        let c: Vec<u8> = (0..width * height / 2)
            .map(|i| (i * 11 % 253) as u8)
            .collect();
        let s = Source {
            y: y.clone(),
            c: c.clone(),
            width,
        };
        let mb = s.macroblock(1, 1);
        for (j, i) in (0..16).flat_map(|j| (0..16).map(move |i| (j, i))) {
            let (x, line) = ((16 + i).min(17), (16 + j).min(19));
            assert_eq!(mb.y[j][i], y[line * width + x]);
        }
        for (j, i) in (0..8).flat_map(|j| (0..8).map(move |i| (j, i))) {
            let (x, line) = ((8 + i).min(8), (8 + j).min(9));
            assert_eq!(mb.c[0][j][i], c[line * width + 2 * x]);
            assert_eq!(mb.c[1][j][i], c[line * width + 2 * x + 1]);
        }
    }
}
