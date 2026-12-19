//! A plane of samples, with room past the frame's edge for the blocks that cross it, or a
//! window of one: the part a tile reconstructs, addressed as the whole plane is.

/// Samples of one plane, `stride` to a row; every sample is at most 16 bits. A window holds
/// only the samples from column `x0` and row `y0` on.
#[derive(Debug, Clone, Default)]
pub(crate) struct Plane {
    samples: Vec<u16>,
    stride: usize,
    x0: usize,
    y0: usize,
}

impl Plane {
    /// A plane of `width` × `rows` samples set to `fill`.
    pub(crate) fn new(width: usize, rows: usize, fill: u16) -> Self {
        Self {
            samples: vec![fill; width * rows],
            stride: width,
            x0: 0,
            y0: 0,
        }
    }

    /// The window of `width` × `rows` samples from column `x0` and row `y0` of a plane, set
    /// to 0.
    pub(crate) fn window(x0: usize, y0: usize, width: usize, rows: usize) -> Self {
        Self {
            x0,
            y0,
            ..Self::new(width, rows, 0)
        }
    }

    /// How many samples a row holds.
    pub(crate) fn width(&self) -> usize {
        self.stride
    }

    /// The samples of a whole plane by rows, each of [`Plane::width`]; none for a window.
    pub(crate) fn whole(&self) -> Option<&[u16]> {
        (self.x0 == 0 && self.y0 == 0 && self.stride > 0).then_some(self.samples.as_slice())
    }

    /// Whether this is a whole plane of `width` × `rows` samples.
    pub(crate) fn is(&self, width: usize, rows: usize) -> bool {
        self.stride == width && self.whole().is_some_and(|s| s.len() == width * rows)
    }

    /// How many rows it holds.
    pub(crate) fn rows(&self) -> usize {
        self.samples.len().checked_div(self.stride).unwrap_or(0)
    }

    /// The column and the row just past the last ones held: a window's own, not its sizes.
    #[cfg(test)]
    pub(crate) fn end(&self) -> (usize, usize) {
        (self.x0 + self.stride, self.y0 + self.rows())
    }

    /// Where column `x` of row `y` is held, if it is.
    fn index(&self, x: usize, y: usize) -> Option<usize> {
        let (x, y) = (x.checked_sub(self.x0)?, y.checked_sub(self.y0)?);
        (x < self.stride).then_some(y * self.stride + x)
    }

    /// The sample at column `x`, row `y`, or 0 outside the plane.
    pub(crate) fn at(&self, x: usize, y: usize) -> i32 {
        self.index(x, y)
            .and_then(|i| self.samples.get(i))
            .map_or(0, |&s| i32::from(s))
    }

    /// The samples from column `x` of row `y` to `len` columns on, as far as the plane holds.
    fn span(&self, x: usize, y: usize, len: usize) -> std::ops::Range<usize> {
        let Some(start) = self.index(x, y) else {
            return 0..0;
        };
        let start = start.min(self.samples.len());
        let end = (start + len.min(self.stride - (x - self.x0))).min(self.samples.len());
        start..end
    }

    /// The samples from column `x` of row `y` to the plane's last, a row every
    /// [`Plane::width`]; none if the plane doesn't hold that sample.
    pub(crate) fn from(&self, x: usize, y: usize) -> &[u16] {
        let at = self.index(x, y).unwrap_or(usize::MAX);
        self.samples.get(at..).unwrap_or(&[])
    }

    /// Row `y`, from column `x`, `len` samples or as many as there are.
    pub(crate) fn row(&self, x: usize, y: usize, len: usize) -> &[u16] {
        self.samples.get(self.span(x, y, len)).unwrap_or(&[])
    }

    /// Sets the sample at column `x`, row `y` to `value`; nothing outside the plane.
    pub(crate) fn set(&mut self, x: usize, y: usize, value: u16) {
        if let Some(s) = self.index(x, y).and_then(|i| self.samples.get_mut(i)) {
            *s = value;
        }
    }

    /// Row `y` from column `x` for writing, `len` samples or as many as there are.
    pub(crate) fn row_mut(&mut self, x: usize, y: usize, len: usize) -> &mut [u16] {
        let span = self.span(x, y, len);
        self.samples.get_mut(span).unwrap_or(&mut [])
    }

    /// Copies this window's samples from row `from` on into `plane`, at the same places.
    pub(crate) fn copy_into(&self, plane: &mut impl Samples, from: usize) {
        for (i, line) in self.samples.chunks(self.stride.max(1)).enumerate() {
            if self.y0 + i < from {
                continue;
            }
            let dst = plane.row_mut(self.x0, self.y0 + i, line.len());
            let n = dst.len();
            dst.copy_from_slice(line.get(..n).unwrap_or(&[]));
        }
    }
}

/// Samples addressed by column and row: a [`Plane`], or a [`Band`] of one.
pub(crate) trait Samples {
    /// The sample at `x`, `y`; 0 outside.
    fn at(&self, x: usize, y: usize) -> i32;
    /// The samples of row `y` from column `x`, `len` of them or as many as the row holds.
    fn row(&self, x: usize, y: usize, len: usize) -> &[u16];
    /// Sets the sample at `x`, `y`, if it is held.
    fn set(&mut self, x: usize, y: usize, value: u16);
    /// [`Samples::row`], to change.
    fn row_mut(&mut self, x: usize, y: usize, len: usize) -> &mut [u16];
}

impl Samples for Plane {
    fn at(&self, x: usize, y: usize) -> i32 {
        Plane::at(self, x, y)
    }

    fn row(&self, x: usize, y: usize, len: usize) -> &[u16] {
        Plane::row(self, x, y, len)
    }

    fn set(&mut self, x: usize, y: usize, value: u16) {
        Plane::set(self, x, y, value);
    }

    fn row_mut(&mut self, x: usize, y: usize, len: usize) -> &mut [u16] {
        Plane::row_mut(self, x, y, len)
    }
}

/// Some whole rows of a plane, borrowed to be changed while other bands of it are, and
/// addressed as the whole plane is.
#[derive(Debug)]
pub(crate) struct Band<'a> {
    samples: &'a mut [u16],
    stride: usize,
    x0: usize,
    y0: usize,
}

impl Plane {
    /// The plane as bands of rows: the first of `first` rows, the others of `rows` each, the
    /// last of what is left.
    pub(crate) fn bands_mut(&mut self, first: usize, rows: usize) -> Vec<Band<'_>> {
        let (stride, x0, y0) = (self.stride, self.x0, self.y0);
        let cut = (first * stride).min(self.samples.len());
        let (head, rest) = self.samples.split_at_mut(cut);
        let band = |samples, y0| Band {
            samples,
            stride,
            x0,
            y0,
        };
        let others = rest.chunks_mut((rows * stride).max(1)).enumerate();
        std::iter::once(band(head, y0))
            .chain(others.map(|(i, samples)| band(samples, y0 + first + i * rows)))
            .collect()
    }
}

impl Band<'_> {
    /// Where the samples of row `y` from column `x` lie, `len` of them or as many as the row
    /// holds; nowhere outside the band.
    fn span(&self, x: usize, y: usize, len: usize) -> std::ops::Range<usize> {
        let (Some(dx), Some(dy)) = (x.checked_sub(self.x0), y.checked_sub(self.y0)) else {
            return 0..0;
        };
        if dx >= self.stride {
            return 0..0;
        }
        let start = (dy * self.stride + dx).min(self.samples.len());
        let end = (start + len.min(self.stride - dx)).min(self.samples.len());
        start..end
    }
}

impl Band<'_> {
    /// Copies into the band the samples `plane` holds at the band's rows and columns.
    pub(crate) fn copy_from(&mut self, plane: &Plane) {
        let (stride, x0, y0) = (self.stride.max(1), self.x0, self.y0);
        for (i, into) in self.samples.chunks_mut(stride).enumerate() {
            let line = plane.row(x0, y0 + i, into.len());
            let n = into.len().min(line.len());
            if let (Some(into), Some(line)) = (into.get_mut(..n), line.get(..n)) {
                into.copy_from_slice(line);
            }
        }
    }
}

impl Samples for Band<'_> {
    fn at(&self, x: usize, y: usize) -> i32 {
        self.row(x, y, 1).first().map_or(0, |&s| i32::from(s))
    }

    fn row(&self, x: usize, y: usize, len: usize) -> &[u16] {
        self.samples.get(self.span(x, y, len)).unwrap_or(&[])
    }

    fn set(&mut self, x: usize, y: usize, value: u16) {
        if let Some(s) = self.row_mut(x, y, 1).first_mut() {
            *s = value;
        }
    }

    fn row_mut(&mut self, x: usize, y: usize, len: usize) -> &mut [u16] {
        let span = self.span(x, y, len);
        self.samples.get_mut(span).unwrap_or(&mut [])
    }
}

#[cfg(test)]
mod tests {
    use super::{Plane, Samples};

    #[test]
    fn bands_hold_their_rows_of_the_plane_and_nothing_else() {
        let mut plane = Plane::new(6, 10, 0);
        for y in 0..10 {
            for x in 0..6 {
                plane.set(x, y, (10 * y + x) as u16);
            }
        }
        let whole = plane.clone();
        let mut bands = plane.bands_mut(4, 4);
        assert_eq!(bands.len(), 3);
        for (i, band) in bands.iter_mut().enumerate() {
            for y in 0..12 {
                let inside = y / 4 == i && y < 10;
                for x in 0..8 {
                    let held = if inside && x < 6 { whole.at(x, y) } else { 0 };
                    assert_eq!(band.at(x, y), held, "band {i} at {x}, {y}");
                }
                let row = if inside { whole.row(2, y, 9) } else { &[] };
                assert_eq!(band.row(2, y, 9), row);
            }
            // Setting outside the band changes nothing; inside, that sample.
            band.set(0, 4 * i + 4, 999);
            band.set(6, 4 * i, 999);
            band.set(5, 4 * i + 1, 7);
            band.row_mut(0, 4 * i, 2).fill(3);
        }
        for y in 0..10 {
            for x in 0..6 {
                let new = match (x, y % 4) {
                    (0 | 1, 0) => 3,
                    (5, 1) => 7,
                    _ => whole.at(x, y),
                };
                assert_eq!(plane.at(x, y), new, "at {x}, {y}");
            }
        }
    }
}
