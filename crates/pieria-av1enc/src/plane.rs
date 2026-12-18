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

    /// How many rows it holds.
    pub(crate) fn rows(&self) -> usize {
        self.samples.len().checked_div(self.stride).unwrap_or(0)
    }

    /// The column and the row just past the last ones held: a window's own, not its sizes.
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
    pub(crate) fn copy_into(&self, plane: &mut Self, from: usize) {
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
