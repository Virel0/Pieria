//! Values for a picture's blocks, such as their motion, held only for the lines still needed.

use pieria_core::{Error, Limits};

/// A value for each block of a picture, in a grid `width` blocks across, holding only the
/// lines still needed, as a [`Plane`](crate::plane::Plane) does: a picture's worth would push its samples out of the
/// processor's caches.
#[derive(Debug, Clone, Default)]
pub(crate) struct Grid<T> {
    /// The lines held.
    data: Vec<T>,
    /// A line of default values: new lines are copies of it, quicker than writing each value.
    blank: Vec<T>,
    pub(crate) width: usize,
    pub(crate) height: usize,
    /// The first line held, and the first still needed.
    base: usize,
    done: usize,
}

impl<T: Copy + Default> Grid<T> {
    /// Makes this a grid of `width` by `height` values, holding no line yet. The whole grid is
    /// within `limits`.
    pub(crate) fn reset(
        &mut self,
        width: usize,
        height: usize,
        limits: &Limits,
    ) -> Result<(), Error> {
        let count = (width as u64).saturating_mul(height as u64);
        limits.elements(count, 0)?;
        limits.allocation(count.saturating_mul(size_of::<T>() as u64), 0)?;
        self.data.clear();
        self.blank.resize(width, T::default());
        (self.width, self.height) = (width, height);
        (self.base, self.done) = (0, 0);
        Ok(())
    }

    /// Makes the grid hold its lines from those not let go to line `end`, or its last; those
    /// it didn't hold before are of default values.
    pub(crate) fn cover(&mut self, end: usize) {
        let end = end.min(self.height);
        let held = self.base + self.data.len() / self.width.max(1);
        if end <= held {
            return;
        }
        let from = self.done.min(held);
        if from > self.base {
            // Move what is still needed up over the lines let go.
            let at = (from - self.base) * self.width;
            self.data.copy_within(at.., 0);
            self.data.truncate(self.data.len() - at);
            self.base = from;
        }
        let from = self.base + self.data.len() / self.width.max(1);
        self.data.reserve((end - from) * self.width);
        for _ in from..end {
            self.data.extend_from_slice(&self.blank);
        }
    }

    /// Says the lines above `line` are no longer needed.
    pub(crate) fn let_go(&mut self, line: usize) {
        self.done = self.done.max(line);
    }

    /// Where line `y` starts among the values held; past their end if it isn't.
    #[inline(always)]
    fn start(&self, y: usize) -> usize {
        y.checked_sub(self.base)
            .map_or(self.data.len(), |line| line * self.width)
    }

    /// Line `y` of the grid, empty if it isn't held.
    #[inline]
    pub(crate) fn row(&self, y: usize) -> &[T] {
        let at = self.start(y);
        self.data.get(at..at + self.width).unwrap_or_default()
    }

    /// The value of block (`x`, `y`), the default outside the lines held.
    #[inline]
    pub(crate) fn get(&self, x: usize, y: usize) -> T {
        if x >= self.width {
            return T::default();
        }
        self.data
            .get(self.start(y) + x)
            .copied()
            .unwrap_or_default()
    }

    /// The value of block (`x`, `y`) to change, if the grid holds it.
    #[cfg(test)]
    pub(crate) fn at(&mut self, x: usize, y: usize) -> Option<&mut T> {
        if x >= self.width {
            return None;
        }
        let at = self.start(y) + x;
        self.data.get_mut(at)
    }

    /// Changes each value of the `w` by `h` blocks from (`x`, `y`) that the grid holds.
    #[inline]
    pub(crate) fn each(&mut self, x: usize, y: usize, w: usize, h: usize, f: impl Fn(&mut T)) {
        let x1 = (x + w).min(self.width);
        let w = x1 - x.min(x1);
        let from = self
            .data
            .get_mut(y.wrapping_sub(self.base).saturating_mul(self.width)..);
        let from = from.and_then(|d| d.get_mut(x..)).unwrap_or_default();
        // Most blocks are of these widths, whose lines need no loop.
        match w {
            1 => Self::blocks::<1>(from, self.width, h, f),
            2 => Self::blocks::<2>(from, self.width, h, f),
            4 => Self::blocks::<4>(from, self.width, h, f),
            8 => Self::blocks::<8>(from, self.width, h, f),
            _ => {
                for line in from.chunks_mut(self.width.max(1)).take(h) {
                    line.iter_mut().take(w).for_each(&f);
                }
            }
        }
    }

    /// Changes the first `W` values of each of `h` lines `stride` apart, the first at the start
    /// of `from`.
    #[inline(always)]
    fn blocks<const W: usize>(from: &mut [T], stride: usize, h: usize, f: impl Fn(&mut T)) {
        let mut from = from;
        for _ in 0..h {
            let Some(line) = from.first_chunk_mut::<W>() else {
                return;
            };
            line.iter_mut().for_each(&f);
            from = from.get_mut(stride..).unwrap_or_default();
        }
    }
}

#[cfg(test)]
mod tests;
