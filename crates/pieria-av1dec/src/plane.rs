//! Sample planes and block grids: the storage a picture's samples and per-block values live
//! in. Reads outside one give a default and writes outside one do nothing, so damaged data
//! can't reach past them.

use pieria_core::{Error, Limits};

/// One colour plane, samples of up to 16 bits a line after another with no padding.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Plane {
    pub(crate) data: Vec<u16>,
    pub(crate) width: usize,
    pub(crate) height: usize,
}

impl Plane {
    /// A plane of `width` by `height` samples of `value`, within `limits`.
    pub(crate) fn new(
        width: usize,
        height: usize,
        value: u16,
        limits: &Limits,
    ) -> Result<Self, Error> {
        let count = (width as u64).saturating_mul(height as u64);
        let len = limits.allocation(count.saturating_mul(2), 0)? / 2;
        Ok(Self {
            data: vec![value; len],
            width,
            height,
        })
    }

    /// `len` samples of line `y` from `x`, cut short at the plane's edge; nothing outside it.
    #[inline]
    pub(crate) fn row(&self, x: usize, y: usize, len: usize) -> &[u16] {
        if y >= self.height || x >= self.width {
            return &[];
        }
        let at = y * self.width + x;
        let len = len.min(self.width - x);
        self.data.get(at..at + len).unwrap_or_default()
    }

    /// As [`Plane::row`], to write.
    #[inline]
    pub(crate) fn row_mut(&mut self, x: usize, y: usize, len: usize) -> &mut [u16] {
        if y >= self.height || x >= self.width {
            return &mut [];
        }
        let at = y * self.width + x;
        let len = len.min(self.width - x);
        self.data.get_mut(at..at + len).unwrap_or_default()
    }

    /// The rows of the `w` by `h` samples from (`x`, `y`), to write, as far as the plane holds
    /// them.
    pub(crate) fn rows_mut(
        &mut self,
        x: usize,
        y: usize,
        w: usize,
        h: usize,
    ) -> impl Iterator<Item = &mut [u16]> {
        let from = (y * self.width).min(self.data.len());
        let rows = self.data.get_mut(from..).unwrap_or_default();
        let rows = rows.chunks_exact_mut(self.width.max(1)).take(h);
        rows.map(move |row| {
            let end = (x + w).min(row.len());
            row.get_mut(x..end).unwrap_or_default()
        })
    }

    /// The sample at (`x`, `y`), 0 outside the plane.
    #[inline]
    pub(crate) fn get(&self, x: usize, y: usize) -> u16 {
        if x >= self.width {
            return 0;
        }
        self.data.get(y * self.width + x).copied().unwrap_or(0)
    }

    /// Writes the sample at (`x`, `y`); nothing outside the plane.
    #[inline]
    pub(crate) fn set(&mut self, x: usize, y: usize, value: u16) {
        if x < self.width
            && let Some(s) = self.data.get_mut(y * self.width + x)
        {
            *s = value;
        }
    }
}

/// A value for each block of a picture, in a grid `width` blocks across. Its rows are held in
/// bands of [`BAND`], each an allocation of its own, so that a large picture's grid stays
/// within the limit on one allocation.
#[derive(Debug, Clone, Default)]
pub(crate) struct Grid<T> {
    bands: Vec<Vec<T>>,
    pub(crate) width: usize,
    pub(crate) height: usize,
}

/// How many rows of a grid one allocation holds.
const BAND: usize = 64;

impl<T: Copy + Default> Grid<T> {
    /// A grid of `width` by `height` default values, within `limits`.
    pub(crate) fn new(width: usize, height: usize, limits: &Limits) -> Result<Self, Error> {
        let count = (width as u64).saturating_mul(height as u64);
        limits.elements(count, 0)?;
        let band = (width as u64).saturating_mul(BAND as u64);
        limits.allocation(band.saturating_mul(size_of::<T>() as u64), 0)?;
        let bands = (0..height.div_ceil(BAND))
            .map(|i| vec![T::default(); width * BAND.min(height - i * BAND)])
            .collect();
        Ok(Self {
            bands,
            width,
            height,
        })
    }

    /// The value of block (`x`, `y`), the default outside the grid.
    #[inline]
    pub(crate) fn get(&self, x: usize, y: usize) -> T {
        if x >= self.width {
            return T::default();
        }
        self.bands
            .get(y / BAND)
            .and_then(|band| band.get((y % BAND) * self.width + x))
            .copied()
            .unwrap_or_default()
    }

    /// The values of row `y`; none outside the grid.
    #[inline]
    pub(crate) fn row(&self, y: usize) -> &[T] {
        let at = (y % BAND) * self.width;
        let band = self.bands.get(y / BAND);
        band.and_then(|band| band.get(at..at + self.width))
            .unwrap_or_default()
    }

    /// Changes each value of the `w` by `h` blocks from (`x`, `y`) that the grid holds.
    #[inline]
    pub(crate) fn each(&mut self, x: usize, y: usize, w: usize, h: usize, f: impl Fn(&mut T)) {
        let x1 = (x + w).min(self.width);
        for row in y..(y + h).min(self.height) {
            let at = (row % BAND) * self.width;
            let values = self
                .bands
                .get_mut(row / BAND)
                .and_then(|band| band.get_mut(at + x.min(x1)..at + x1));
            for v in values.unwrap_or_default() {
                f(v);
            }
        }
    }
}
