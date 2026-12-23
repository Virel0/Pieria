//! Sample planes and block grids: the storage a picture's samples and per-block values live
//! in. Reads outside one give a default and writes outside one do nothing, so damaged data
//! can't reach past them.

use pieria_core::{Error, Limits};

/// One colour plane, samples of up to 16 bits a line after another with no padding.
#[derive(Debug, Clone, Default)]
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

    /// The sample at (`x`, `y`), each clamped into the plane: a reference picture's samples
    /// outside it are its nearest ones (8.5.3.3.3).
    #[inline]
    pub(crate) fn clamped(&self, x: i32, y: i32) -> u16 {
        let x = x.clamp(0, self.width as i32 - 1) as usize;
        let y = y.clamp(0, self.height as i32 - 1) as usize;
        self.data.get(y * self.width + x).copied().unwrap_or(0)
    }

    /// `len` samples of line `y` from `x`, or nothing if the plane doesn't hold them all.
    #[inline]
    pub(crate) fn row(&self, x: usize, y: usize, len: usize) -> &[u16] {
        if y >= self.height || x + len > self.width {
            return &[];
        }
        let at = y * self.width + x;
        self.data.get(at..at + len).unwrap_or_default()
    }

    /// As [`Plane::row`], to write.
    #[inline]
    pub(crate) fn row_mut(&mut self, x: usize, y: usize, len: usize) -> &mut [u16] {
        if y >= self.height || x + len > self.width {
            return &mut [];
        }
        let at = y * self.width + x;
        self.data.get_mut(at..at + len).unwrap_or_default()
    }

    /// The sample at (`x`, `y`), 0 outside the plane.
    #[inline]
    pub(crate) fn get(&self, x: usize, y: usize) -> u16 {
        if x >= self.width {
            return 0;
        }
        self.data.get(y * self.width + x).copied().unwrap_or(0)
    }

    /// Sets the sample at (`x`, `y`), if the plane holds it.
    #[inline]
    pub(crate) fn set(&mut self, x: usize, y: usize, value: u16) {
        if x < self.width
            && let Some(s) = self.data.get_mut(y * self.width + x)
        {
            *s = value;
        }
    }
}

/// A value for each block of a picture, in a grid `width` blocks across.
#[derive(Debug, Clone, Default)]
pub(crate) struct Grid<T> {
    data: Vec<T>,
    pub(crate) width: usize,
    pub(crate) height: usize,
}

impl<T: Copy + Default> Grid<T> {
    /// A grid of `width` by `height` default values, within `limits`.
    pub(crate) fn new(width: usize, height: usize, limits: &Limits) -> Result<Self, Error> {
        let count = (width as u64).saturating_mul(height as u64);
        let len = limits.elements(count, 0)?;
        limits.allocation(count.saturating_mul(size_of::<T>() as u64), 0)?;
        Ok(Self {
            data: vec![T::default(); len],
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
        self.data
            .get(y * self.width + x)
            .copied()
            .unwrap_or_default()
    }

    /// The value of block (`x`, `y`) to change, if the grid holds it.
    #[inline]
    pub(crate) fn at(&mut self, x: usize, y: usize) -> Option<&mut T> {
        if x >= self.width {
            return None;
        }
        self.data.get_mut(y * self.width + x)
    }

    /// Changes each value of the `w` by `h` blocks from (`x`, `y`) that the grid holds.
    #[inline]
    pub(crate) fn each(&mut self, x: usize, y: usize, w: usize, h: usize, f: impl Fn(&mut T)) {
        let x1 = (x + w).min(self.width);
        for row in y..(y + h).min(self.height) {
            let at = row * self.width;
            for v in self
                .data
                .get_mut(at + x.min(x1)..at + x1)
                .unwrap_or_default()
            {
                f(v);
            }
        }
    }
}
