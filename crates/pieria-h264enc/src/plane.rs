//! Where samples are kept: the source picture, the strips a picture is reconstructed in, a
//! macroblock row each, and the window of a reference picture a row predicts from.
//!
//! A strip is one row's alone while it is made, and is read by other pictures only once
//! nothing changes it any more. That is why the pictures in work share no plane, and why this
//! needs no `unsafe`. The deblocking filter changes up to three luma lines and one chroma line above a
//! macroblock row, so a strip holds the four luma lines (two chroma lines) above its row in
//! place of its row's own last ones, which the next strip holds.

use crate::intra::{Around, Edges};

/// Luma lines a strip holds above its row's, and chroma lines.
pub(crate) const LIFT: usize = 4;
pub(crate) const LIFT_C: usize = 2;

/// Samples a window holds left and right of the picture, and chroma samples.
pub(crate) const PAD: usize = 32;
const PAD_C: usize = PAD / 2;

/// The macroblock row `row` of a picture, reconstructed: its planes `16 · columns` and
/// `8 · columns` samples wide, with no padding.
#[derive(Debug, Default)]
pub(crate) struct Strip {
    /// Lines `16 · row − 4` to `16 · row + 15`: the first four, the next strip's until its row is
    /// deblocked, mean nothing in row 0.
    pub(crate) y: Vec<u8>,
    /// Lines `8 · row − 2` to `8 · row + 7` of Cb and Cr.
    pub(crate) c: [Vec<u8>; 2],
    /// Samples to a luma line.
    pub(crate) width: usize,
}

impl Strip {
    /// A strip for `columns` macroblocks, its samples 0.
    pub(crate) fn new(columns: usize) -> Self {
        let chroma = || vec![0; 8 * columns * (8 + LIFT_C)];
        Self {
            y: vec![0; 16 * columns * (16 + LIFT)],
            c: [chroma(), chroma()],
            width: 16 * columns,
        }
    }

    /// Puts macroblock `column`'s samples in place.
    pub(crate) fn put(&mut self, column: usize, y: &[[u8; 16]; 16], c: [&[[u8; 8]; 8]; 2]) {
        put(&mut self.y, self.width, (16 * column, LIFT), y);
        for (plane, block) in self.c.iter_mut().zip(c) {
            put(plane, self.width / 2, (8 * column, LIFT_C), block);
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
    let lines = plane.get_mut(y * stride..).unwrap_or_default();
    for (line, row) in lines.chunks_mut(stride.max(1)).zip(block) {
        if let Some(into) = line.get_mut(x..).and_then(<[u8]>::first_chunk_mut::<N>) {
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
    /// Macroblock (`column`, `row`), its samples past the picture's edges repeating the last
    /// ones inside.
    pub(crate) fn macroblock(&self, column: usize, row: usize) -> Samples {
        let y = clipped::<16>(&self.y, self.width, 16 * column, 16 * row, 1);
        let pairs = clipped::<16>(&self.c, self.width, 16 * column, 8 * row, 2);
        let mut c = [[[0; 8]; 8]; 2];
        let [u, v] = &mut c;
        for ((pairs, u), v) in pairs.iter().zip(u).zip(v) {
            for ((pair, u), v) in pairs.as_chunks::<2>().0.iter().zip(u).zip(v) {
                [*u, *v] = *pair;
            }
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
    std::array::from_fn(|i| {
        let start = (y + i).min(lines - 1) * width;
        let line = plane.get(start..start + width).unwrap_or_default();
        if let Some(whole) = line.get(x..).and_then(<[u8]>::first_chunk::<16>) {
            return *whole;
        }
        std::array::from_fn(|i| {
            let at = x + i;
            let at = if at < width {
                at
            } else {
                width - unit + i % unit
            };
            line.get(at).copied().unwrap_or(0)
        })
    })
}

/// The lines of a reference picture a macroblock row may predict from, whole, with [`PAD`]
/// samples repeated past both ends, and its first and last lines past the top and bottom.
#[derive(Debug, Default)]
pub(crate) struct Window {
    y: Vec<u8>,
    c: [Vec<u8>; 2],
    /// Samples to a line of `y`; half as many to one of `c`.
    pub(crate) stride: usize,
    /// The picture's line the first of `y` is, even; half of it for `c`.
    top: isize,
}

impl Window {
    /// Takes the luma lines from `top`, which is even, up to `end`, and the chroma lines beside
    /// them, out of a picture's strips, `strip(row)` for the `rows` of them.
    pub(crate) fn fill<'s>(
        &mut self,
        (top, end): (isize, isize),
        rows: usize,
        strip: impl Fn(usize) -> Option<&'s Strip>,
    ) {
        let Some(width) = strip(0).map(|s| s.width) else {
            return;
        };
        self.stride = width + 2 * PAD;
        self.top = top;
        let plane = |out: &mut Vec<u8>, of: fn(&Strip) -> &[u8], half: usize| {
            let (side, lift, pad) = (16 / half, LIFT / half, PAD / half);
            let width = width / half;
            out.clear();
            for line in top / half as isize..end / half as isize {
                let line = line.clamp(0, (rows * side) as isize - 1) as usize;
                let row = ((line + lift) / side).min(rows - 1);
                let start = (line + lift - row * side) * width;
                let samples = strip(row).and_then(|s| of(s).get(start..start + width));
                let samples = samples.unwrap_or_default();
                let ends = (samples.first(), samples.last());
                let (first, last) = (ends.0.map_or(0, |&s| s), ends.1.map_or(0, |&s| s));
                out.resize(out.len() + pad, first);
                out.extend_from_slice(samples);
                out.resize(out.len() + pad, last);
            }
        };
        plane(&mut self.y, |s| &s.y, 1);
        let [u, v] = &mut self.c;
        plane(u, |s| &s.c[0], 2);
        plane(v, |s| &s.c[1], 2);
    }

    /// The luma samples from the picture's column `x`, line `y` on, lines [`Window::stride`]
    /// apart; none for a place not held.
    #[inline(always)]
    pub(crate) fn luma(&self, x: isize, y: isize) -> &[u8] {
        let (x, y) = (x + PAD as isize, y - self.top);
        let at = usize::try_from(x).ok().zip(usize::try_from(y).ok());
        at.and_then(|(x, y)| self.y.get(y * self.stride + x..))
            .unwrap_or_default()
    }

    /// The samples of Cb (0) or Cr (1) from column `x`, line `y` of its plane on.
    #[inline(always)]
    pub(crate) fn chroma(&self, plane: usize, x: isize, y: isize) -> &[u8] {
        let (x, y) = (x + PAD_C as isize, y - self.top / 2);
        let at = usize::try_from(x).ok().zip(usize::try_from(y).ok());
        let samples = self.c.get(plane).map_or(&[][..], |c| c);
        at.and_then(|(x, y)| samples.get(y * (self.stride / 2) + x..))
            .unwrap_or_default()
    }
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
        let above = std::iter::once(p.corner).chain(p.top).chain(above_right);
        for (s, v) in first.iter_mut().skip(LEFT - 1).zip(above) {
            *s = v;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_repeats_the_pictures_edges() {
        // Three strips of a 32 × 48 picture whose samples say where they are.
        let sample = |x: usize, y: usize| (3 * x + 5 * y) as u8;
        let strips: Vec<Strip> = (0..3)
            .map(|row| {
                let mut s = Strip::new(2);
                for (i, v) in s.y.iter_mut().enumerate() {
                    *v = sample(i % 32, (16 * row + i / 32).saturating_sub(4));
                }
                for (p, c) in s.c.iter_mut().enumerate() {
                    for (i, v) in c.iter_mut().enumerate() {
                        *v = sample(i % 16, (8 * row + i / 16).saturating_sub(2)) ^ p as u8;
                    }
                }
                s
            })
            .collect();
        let mut w = Window::default();
        w.fill((-10, 60), 3, |row| strips.get(row));
        for y in -10..60isize {
            for x in -32..64isize {
                let inside = sample(x.clamp(0, 31) as usize, y.clamp(0, 47) as usize);
                assert_eq!(w.luma(x, y)[0], inside, "({x}, {y})");
            }
        }
        for y in -5..30isize {
            for x in -16..32isize {
                let inside = sample(x.clamp(0, 15) as usize, y.clamp(0, 23) as usize);
                assert_eq!(w.chroma(0, x, y)[0], inside);
                assert_eq!(w.chroma(1, x, y)[0], inside ^ 1);
            }
        }
        assert!(w.luma(-33, 0).is_empty() && w.luma(0, 60).is_empty());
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
