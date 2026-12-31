//! Planes with borders: the samples of a frame extended to whole superblocks, and around
//! them as many more on every side as a block predicted from past the frame's edges reads,
//! each the nearest sample of the frame, as 7.11.3.3 clamps a reference's coordinates. So
//! a block is read where it lies wherever a vector may point.

use super::sample::Sample;

/// How many luma samples past each edge a plane holds: a block of 64 as far out as a
/// search looks (16 samples past the frame and a quarter sample more), the three samples
/// before it and the four after that the eight-tap filter reads, and a multiple of 32.
pub(crate) const PAD: usize = 96;

/// One plane of a frame, with its borders.
#[derive(Debug, Clone, Default)]
pub(crate) struct Plane<T> {
    samples: Vec<T>,
    /// How far apart rows start: the width and both borders.
    stride: usize,
    /// How many samples lie past each edge.
    pad: usize,
    /// The width and height inside the borders, whole superblocks.
    width: usize,
    rows: usize,
}

impl<T: Sample> Plane<T> {
    /// A plane of `width` × `rows` samples with `pad` more on every side, all zero.
    pub(crate) fn new(width: usize, rows: usize, pad: usize) -> Self {
        let stride = width + 2 * pad;
        Self {
            samples: vec![T::default(); stride * (rows + 2 * pad)],
            stride,
            pad,
            width,
            rows,
        }
    }

    /// Whether this is a plane of those sizes.
    pub(crate) fn is(&self, width: usize, rows: usize, pad: usize) -> bool {
        (self.width, self.rows, self.pad) == (width, rows, pad) && !self.samples.is_empty()
    }

    /// How far apart rows start.
    pub(crate) fn stride(&self) -> usize {
        self.stride
    }

    /// The width and height inside the borders.
    pub(crate) fn size(&self) -> (usize, usize) {
        (self.width, self.rows)
    }

    /// The samples from column `x` of row `y` on, either of which may lie in the borders;
    /// none outside them.
    #[inline]
    pub(crate) fn from(&self, x: i64, y: i64) -> &[T] {
        let pad = self.pad as i64;
        let (x, y) = (x + pad, y + pad);
        if x < 0 || y < 0 || x >= self.stride as i64 {
            return &[];
        }
        let at = y as usize * self.stride + x as usize;
        self.samples.get(at..).unwrap_or(&[])
    }

    /// The plane as bands of `tall` rows, the first with the rows above the frame and the
    /// last with those below.
    pub(crate) fn bands_mut(&mut self, tall: usize) -> Vec<Band<'_, T>> {
        let (stride, pad) = (self.stride, self.pad);
        let count = self.rows.div_ceil(tall.max(1)).max(1);
        let mut rest = self.samples.as_mut_slice();
        let mut bands = Vec::with_capacity(count);
        for k in 0..count {
            let first = if k == 0 { 0 } else { pad + k * tall };
            let end = if k + 1 == count {
                self.rows + 2 * pad
            } else {
                pad + (k + 1) * tall
            };
            let (samples, after) = rest.split_at_mut(((end - first) * stride).min(rest.len()));
            rest = after;
            bands.push(Band {
                samples,
                stride,
                pad,
                y0: first as i64 - pad as i64,
            });
        }
        bands
    }
}

/// Some whole rows of a [`Plane`], borrowed to be changed while other bands of it are.
#[derive(Debug)]
pub(crate) struct Band<'a, T> {
    samples: &'a mut [T],
    stride: usize,
    pad: usize,
    /// The first row held, which lies above the frame for the first band.
    y0: i64,
}

impl<T: Sample> Band<'_, T> {
    /// Where column `x` of row `y` lies, if the band holds that row.
    #[inline]
    fn index(&self, x: i64, y: i64) -> Option<usize> {
        let (x, y) = (x + self.pad as i64, y - self.y0);
        (x >= 0 && y >= 0 && x < self.stride as i64).then(|| y as usize * self.stride + x as usize)
    }

    /// How far apart rows start.
    pub(crate) fn stride(&self) -> usize {
        self.stride
    }

    /// The samples from column `x` of row `y` on; none outside the band.
    #[inline]
    pub(crate) fn from(&self, x: i64, y: i64) -> &[T] {
        let at = self.index(x, y).unwrap_or(usize::MAX);
        self.samples.get(at..).unwrap_or(&[])
    }

    /// [`Band::from`], to change.
    #[inline]
    pub(crate) fn rest_mut(&mut self, x: i64, y: i64) -> &mut [T] {
        let at = self.index(x, y).unwrap_or(usize::MAX);
        self.samples.get_mut(at..).unwrap_or(&mut [])
    }

    /// Copies the `w` × `h` block `block`, by rows, to column `x` of row `y`.
    pub(crate) fn put(&mut self, (x, y): (usize, usize), (w, h): (usize, usize), block: &[T]) {
        let stride = self.stride;
        let into = self.rest_mut(x as i64, y as i64);
        for (line, row) in block.chunks(w.max(1)).take(h).zip(into.chunks_mut(stride)) {
            if let Some(row) = row.get_mut(..line.len()) {
                row.copy_from_slice(line);
            }
        }
    }

    /// Copies the 8 × 8 block `block` to column `x` of row `y`, which the band holds.
    #[inline]
    pub(crate) fn put_eight(&mut self, (x, y): (usize, usize), block: &[[T; 8]; 8]) {
        let stride = self.stride;
        let Some(first) = self.index(x as i64, y as i64) else {
            return;
        };
        for (i, line) in block.iter().enumerate() {
            let into = self.samples.get_mut(first + i * stride..);
            if let Some(into) = into.and_then(|into| into.first_chunk_mut::<8>()) {
                *into = *line;
            }
        }
    }

    /// Fills the borders beside and, for the first and the last band, above and below a
    /// frame of which `width` × `height` samples show: every sample of the band past those
    /// becomes the nearest that shows.
    pub(crate) fn extend(&mut self, width: usize, height: usize) {
        let (stride, pad) = (self.stride, self.pad);
        if width == 0 || height == 0 {
            return;
        }
        let rows = self.samples.len() / stride.max(1);
        let shown = |i: usize| (0..height as i64).contains(&(self.y0 + i as i64));
        for (i, row) in self.samples.chunks_mut(stride).enumerate() {
            if !(0..height as i64).contains(&(self.y0 + i as i64)) {
                continue;
            }
            let (left, rest) = row.split_at_mut(pad);
            let (inside, right) = rest.split_at_mut(width.min(rest.len()));
            left.fill(inside.first().copied().unwrap_or_default());
            right.fill(inside.last().copied().unwrap_or_default());
        }
        // The rows above the frame take its first row, those below its last.
        let Some(first) = (0..rows).find(|&i| shown(i)) else {
            return;
        };
        let last = (0..rows).rfind(|&i| shown(i)).unwrap_or(first);
        self.repeat(first, 0..first);
        self.repeat(last, last + 1..rows);
    }

    /// Copies row `from` of the band over its rows `into`, all before it or all after.
    fn repeat(&mut self, from: usize, into: std::ops::Range<usize>) {
        let stride = self.stride;
        if into.is_empty() {
            return;
        }
        if into.end <= from {
            let (before, rest) = self.samples.split_at_mut(from * stride);
            let line = rest.get(..stride).unwrap_or(&[]);
            for row in before.chunks_mut(stride).skip(into.start) {
                row.copy_from_slice(line.get(..row.len()).unwrap_or(&[]));
            }
        } else {
            let (rest, after) = self.samples.split_at_mut(into.start * stride);
            let line = rest.get(from * stride..).and_then(|r| r.get(..stride));
            for row in after.chunks_mut(stride) {
                row.copy_from_slice(line.and_then(|l| l.get(..row.len())).unwrap_or(&[]));
            }
        }
    }
}

/// The three planes of a 4:2:0 frame, chroma's borders half of luma's.
#[derive(Debug, Clone, Default)]
pub(crate) struct Frame<T> {
    pub(crate) planes: [Plane<T>; 3],
}

impl<T: Sample> Frame<T> {
    /// A frame whose luma plane inside its borders is `width` × `rows`, whole superblocks.
    pub(crate) fn new(width: usize, rows: usize) -> Self {
        Self {
            planes: std::array::from_fn(|plane| {
                let sub = plane.min(1);
                Plane::new(width >> sub, rows >> sub, PAD >> sub)
            }),
        }
    }

    /// Whether this is a frame of that luma size.
    pub(crate) fn is(&self, width: usize, rows: usize) -> bool {
        self.planes.iter().enumerate().all(|(plane, p)| {
            let sub = plane.min(1);
            p.is(width >> sub, rows >> sub, PAD >> sub)
        })
    }

    /// Each superblock row of the frame as its band of every plane.
    pub(crate) fn rows_mut(&mut self) -> Vec<[Band<'_, T>; 3]> {
        let [y, u, v] = &mut self.planes;
        let bands = y.bands_mut(64).into_iter();
        let chroma = u.bands_mut(32).into_iter().zip(v.bands_mut(32));
        bands.zip(chroma).map(|(y, (u, v))| [y, u, v]).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{Frame, PAD, Plane};

    #[test]
    fn bands_hold_their_rows_and_the_borders_repeat_the_frame() {
        // Two superblock rows of which 100 × 70 samples show.
        let mut plane = Plane::<u8>::new(128, 128, PAD);
        let mut bands = plane.bands_mut(64);
        assert_eq!(bands.len(), 2);
        for (k, band) in bands.iter_mut().enumerate() {
            for y in 64 * k..64 * k + 64 {
                for (x, s) in band.rest_mut(0, y as i64).iter_mut().take(128).enumerate() {
                    *s = ((x * 7 + y * 13) % 251) as u8;
                }
            }
            band.extend(100, 70);
        }
        let shown = |x: i64, y: i64| {
            let (x, y) = (x.clamp(0, 99) as usize, y.clamp(0, 69) as usize);
            ((x * 7 + y * 13) % 251) as u8
        };
        for y in -(PAD as i64)..128 + PAD as i64 {
            for x in -(PAD as i64)..128 + PAD as i64 {
                assert_eq!(plane.from(x, y)[0], shown(x, y), "at {x}, {y}");
            }
        }
        assert!(plane.from(-(PAD as i64) - 1, 0).is_empty());
        assert!(plane.from(0, 128 + PAD as i64).is_empty());
    }

    #[test]
    fn a_frame_gives_each_superblock_row_of_its_three_planes() {
        let mut frame = Frame::<u16>::new(64, 192);
        assert!(frame.is(64, 192) && !frame.is(64, 128));
        let mut rows = frame.rows_mut();
        assert_eq!(rows.len(), 3);
        for (k, [y, u, v]) in rows.iter_mut().enumerate() {
            y.put((0, 64 * k), (2, 1), &[k as u16 + 1, 9]);
            u.put((30, 32 * k + 31), (1, 1), &[7]);
            assert!(v.from(0, 32 * k as i64 + 32 * 2).is_empty() || k + 1 == 3);
            assert!(y.from(0, 64 * k as i64 - 1).is_empty() || k == 0);
        }
        for k in 0..3 {
            assert_eq!(frame.planes[0].from(0, 64 * k)[..2], [k as u16 + 1, 9]);
            assert_eq!(frame.planes[1].from(30, 32 * k + 31)[0], 7);
        }
    }
}
