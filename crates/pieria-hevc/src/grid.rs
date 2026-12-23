//! Values for a picture's blocks, such as their motion.

use pieria_core::{Error, Limits};

/// A value for each block of a picture, in a grid `width` blocks across.
#[derive(Debug, Clone, Default)]
pub(crate) struct Grid<T> {
    data: Vec<T>,
    pub(crate) width: usize,
    pub(crate) height: usize,
}

impl<T: Copy + Default> Grid<T> {
    /// Makes this a grid of `width` by `height` values, within `limits`, whatever is in them.
    pub(crate) fn reset(
        &mut self,
        width: usize,
        height: usize,
        limits: &Limits,
    ) -> Result<(), Error> {
        let count = (width as u64).saturating_mul(height as u64);
        let len = limits.elements(count, 0)?;
        limits.allocation(count.saturating_mul(size_of::<T>() as u64), 0)?;
        if self.data.len() != len {
            self.data = vec![T::default(); len];
        }
        (self.width, self.height) = (width, height);
        Ok(())
    }

    /// Sets every value to the default.
    pub(crate) fn clear(&mut self) {
        self.data.fill(T::default());
    }

    /// Line `y` of the grid.
    #[inline]
    pub(crate) fn row(&self, y: usize) -> &[T] {
        self.data
            .get(y * self.width..(y + 1) * self.width)
            .unwrap_or_default()
    }

    /// Line `y` of the grid, to change.
    #[inline]
    pub(crate) fn row_mut(&mut self, y: usize) -> &mut [T] {
        self.data
            .get_mut(y * self.width..(y + 1) * self.width)
            .unwrap_or_default()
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
    #[cfg(test)]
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
