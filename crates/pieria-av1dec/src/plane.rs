//! Sample planes and block grids: the storage a picture's samples and per-block values live
//! in. Reads outside one give a default and writes outside one do nothing, so damaged data
//! can't reach past them.
//!
//! A plane holds bytes at 8 bits and 16-bit numbers above. What works on samples is written
//! once for both ([`Sample`]).

use pieria_core::{Error, Limits};

use crate::picture::Either;
use crate::pool::{Pool, Pools};
use crate::shared::Rest;
use crate::simd::cdef::{SIDE, Window, join_bytes, join_words};
use crate::simd::interp::Source;

/// A sample as a plane holds it: a byte at 8 bits, a 16-bit number above.
pub(crate) trait Sample:
    Copy + Default + PartialEq + std::fmt::Debug + Into<u16> + Into<i32> + Into<u32> + Source + 'static
{
    /// The sample `v`, which is within the bit depth.
    fn new(v: i32) -> Self;
    /// [`Sample::new`] of a 16-bit number, for loops that stay in 16-bit lanes.
    fn narrow(v: i16) -> Self;
    /// The window `of`, whichever its samples are.
    fn window(of: &Window<Self>) -> Either<&Window<u8>, &Window<u16>>;
    /// Writes `row` to `to`, but for the first two samples, which are `left`: in one store, as
    /// what is read next lies across the parts of `to`.
    fn joined(to: &mut [Self; SIDE], left: [Self; 2], row: &[Self; SIDE]);
    /// The pool for planes of it.
    fn pool(pools: &Pools) -> &Pool<Self>;
}

impl Sample for u8 {
    #[inline(always)]
    fn new(v: i32) -> Self {
        v as Self
    }

    #[inline(always)]
    fn narrow(v: i16) -> Self {
        v as Self
    }

    #[inline(always)]
    fn window(of: &Window<Self>) -> Either<&Window<u8>, &Window<u16>> {
        Either::Bytes(of)
    }

    #[inline(always)]
    fn joined(to: &mut [Self; SIDE], left: [Self; 2], row: &[Self; SIDE]) {
        join_bytes(to, left, row);
    }

    fn pool(pools: &Pools) -> &Pool<Self> {
        &pools.bytes
    }
}

impl Sample for u16 {
    #[inline(always)]
    fn new(v: i32) -> Self {
        v as Self
    }

    #[inline(always)]
    fn narrow(v: i16) -> Self {
        v as Self
    }

    #[inline(always)]
    fn window(of: &Window<Self>) -> Either<&Window<u8>, &Window<u16>> {
        Either::Words(of)
    }

    #[inline(always)]
    fn joined(to: &mut [Self; SIDE], left: [Self; 2], row: &[Self; SIDE]) {
        join_words(to, left, row);
    }

    fn pool(pools: &Pools) -> &Pool<Self> {
        &pools.words
    }
}

/// One colour plane, its samples a line after another with no padding. Its first lines may be
/// final and others' to read ([`Plane::publish`]): they are outside it then.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Plane<T: Copy = u16> {
    pub(crate) data: Rest<T>,
    pub(crate) width: usize,
    pub(crate) height: usize,
    /// The first line it still holds.
    top: usize,
}

#[cfg(test)]
impl Plane {
    /// [`Plane::of`] in 16 bits.
    pub(crate) fn new(
        width: usize,
        height: usize,
        value: u16,
        limits: &Limits,
    ) -> Result<Self, Error> {
        Self::of(width, height, value, limits)
    }
}

impl<T: Sample> Plane<T> {
    /// How many samples a plane of `width` by `height` has, if it is within `limits`.
    pub(crate) fn fits(width: usize, height: usize, limits: &Limits) -> Result<usize, Error> {
        let count = (width as u64).saturating_mul(height as u64);
        let bytes = count.saturating_mul(size_of::<T>() as u64);
        Ok(limits.allocation(bytes, 0)? / size_of::<T>())
    }

    /// A plane of `width` by `height` samples of `value`, within `limits`.
    pub(crate) fn of(
        width: usize,
        height: usize,
        value: T,
        limits: &Limits,
    ) -> Result<Self, Error> {
        Ok(Self {
            data: Rest::new(vec![value; Self::fits(width, height, limits)?], None),
            width,
            height,
            top: 0,
        })
    }

    /// A plane of `width` by `height` samples, whatever they are, within `limits`.
    pub(crate) fn pooled(
        width: usize,
        height: usize,
        limits: &Limits,
        pools: &Pools,
    ) -> Result<Self, Error> {
        let pool = T::pool(pools);
        let buffer = pool.take(Self::fits(width, height, limits)?);
        Ok(Self {
            data: Rest::new(buffer, Some(pool.clone())),
            width,
            height,
            top: 0,
        })
    }

    /// Makes the lines before `line` final: they are others' to read from now on.
    pub(crate) fn publish(&mut self, line: usize) {
        let line = line.clamp(self.top, self.height);
        self.data.publish((line - self.top) * self.width);
        self.top = line;
    }

    /// The plane to read, none of whose lines is final yet.
    #[inline]
    pub(crate) fn lines(&self) -> Lines<'_, T> {
        Lines {
            data: if self.top == 0 { &self.data } else { &[] },
            width: self.width,
            height: self.height,
        }
    }

    /// Where line `y` starts in what the plane still holds.
    #[inline]
    fn place(&self, y: usize) -> Option<usize> {
        Some(y.checked_sub(self.top)? * self.width)
    }

    /// `len` samples of line `y` from `x`, cut short at the plane's edge; nothing outside it.
    #[inline]
    pub(crate) fn row(&self, x: usize, y: usize, len: usize) -> &[T] {
        let Some(at) = self.place(y).filter(|_| x < self.width) else {
            return &[];
        };
        let len = len.min(self.width - x);
        self.data.get(at + x..at + x + len).unwrap_or_default()
    }

    /// As [`Plane::row`], to write.
    #[inline]
    pub(crate) fn row_mut(&mut self, x: usize, y: usize, len: usize) -> &mut [T] {
        let Some(at) = self.place(y).filter(|_| x < self.width) else {
            return &mut [];
        };
        let len = len.min(self.width - x);
        self.data.get_mut(at + x..at + x + len).unwrap_or_default()
    }

    /// The rows of the `w` by `h` samples from (`x`, `y`), to write, as far as the plane holds
    /// them.
    pub(crate) fn rows_mut(
        &mut self,
        x: usize,
        y: usize,
        w: usize,
        h: usize,
    ) -> impl Iterator<Item = &mut [T]> {
        let from = self.place(y).unwrap_or(usize::MAX).min(self.data.len());
        let rows = self.data.get_mut(from..).unwrap_or_default();
        let rows = rows.chunks_exact_mut(self.width.max(1)).take(h);
        rows.map(move |row| {
            let end = (x + w).min(row.len());
            row.get_mut(x..end).unwrap_or_default()
        })
    }

    /// The samples from (`x`, `y`) on, and how far apart those of two lines are; none outside
    /// the plane.
    #[inline]
    pub(crate) fn from(&self, x: usize, y: usize) -> Option<(&[T], usize)> {
        let at = self.place(y).filter(|_| x < self.width)?;
        Some((self.data.get(at + x..)?, self.width))
    }

    /// The sample at (`x`, `y`), 0 outside the plane.
    #[inline]
    pub(crate) fn get(&self, x: usize, y: usize) -> T {
        self.row(x, y, 1).first().copied().unwrap_or_default()
    }

    /// Writes the sample at (`x`, `y`); nothing outside the plane.
    #[cfg(test)]
    pub(crate) fn set(&mut self, x: usize, y: usize, value: T) {
        if x < self.width
            && let Some(s) = self.row_mut(x, y, 1).first_mut()
        {
            *s = value;
        }
    }
}

/// A plane's samples to read, as far as they are there: all of them, or its first lines while
/// another thread makes the rest.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Lines<'a, T> {
    pub(crate) data: &'a [T],
    pub(crate) width: usize,
    pub(crate) height: usize,
}

impl<'a, T: Sample> Lines<'a, T> {
    /// `len` samples of line `y` from `x`, cut short at the plane's edge; nothing outside it.
    #[inline]
    pub(crate) fn row(&self, x: usize, y: usize, len: usize) -> &'a [T] {
        if y >= self.height || x >= self.width {
            return &[];
        }
        let at = y * self.width + x;
        let len = len.min(self.width - x);
        self.data.get(at..at + len).unwrap_or_default()
    }

    /// The sample at (`x`, `y`), 0 outside the plane.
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
}

impl<'a, T: Sample> From<&'a Plane<T>> for Lines<'a, T> {
    fn from(plane: &'a Plane<T>) -> Self {
        plane.lines()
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
    /// The place of its first value, across and down: a grid may hold a part of the picture.
    left: usize,
    top: usize,
}

/// How many rows of a grid one allocation holds.
const BAND: usize = 64;

impl<T: Copy + Default> Grid<T> {
    /// Whether a grid of `width` by `height` values is within `limits`.
    pub(crate) fn fits(width: usize, height: usize, limits: &Limits) -> Result<(), Error> {
        let count = (width as u64).saturating_mul(height as u64);
        limits.elements(count, 0)?;
        let band = (width as u64).saturating_mul(BAND as u64);
        limits.allocation(band.saturating_mul(size_of::<T>() as u64), 0)?;
        Ok(())
    }

    /// A grid of `width` by `height` default values, within `limits`.
    pub(crate) fn new(width: usize, height: usize, limits: &Limits) -> Result<Self, Error> {
        Self::fits(width, height, limits)?;
        let bands = (0..height.div_ceil(BAND))
            .map(|i| vec![T::default(); width * BAND.min(height - i * BAND)])
            .collect();
        Ok(Self {
            bands,
            width,
            height,
            left: 0,
            top: 0,
        })
    }

    /// [`Grid::new`] with its bands from `pool`, where [`Grid::release`] puts default values.
    pub(crate) fn pooled(
        width: usize,
        height: usize,
        limits: &Limits,
        pool: &Pool<T>,
    ) -> Result<Self, Error> {
        Self::fits(width, height, limits)?;
        let bands =
            (0..height.div_ceil(BAND)).map(|i| pool.take(width * BAND.min(height - i * BAND)));
        Ok(Self {
            bands: bands.collect(),
            width,
            height,
            left: 0,
            top: 0,
        })
    }

    /// Lets go the bands whose rows all lie before `row`, which nobody reads any more, to
    /// `pool`.
    pub(crate) fn release(&mut self, row: usize, pool: &Pool<T>) {
        let whole = row
            .saturating_sub(self.top)
            .min(self.height.next_multiple_of(BAND))
            / BAND;
        for band in self.bands.iter_mut().take(whole) {
            // Here and not as the band is taken again: that is by a thread reading a frame's
            // tiles, which the frame after it waits for.
            let mut band = std::mem::take(band);
            band.fill(T::default());
            pool.put(band);
        }
    }

    /// The grid with its first value at (`left`, `top`).
    pub(crate) fn starting_at(self, left: usize, top: usize) -> Self {
        Self { left, top, ..self }
    }

    /// Changes each value that `from` holds too, by the value there.
    pub(crate) fn copy_from(&mut self, from: &Self, f: impl Fn(&mut T, &T)) {
        for y in from.top..from.top + from.height {
            let to = self.part_mut(from.left, y, from.width);
            to.iter_mut().zip(from.row(y)).for_each(|(to, v)| f(to, v));
        }
    }

    /// The values the grid holds of the `w` of row `y` from `x`, none if `x` lies before its
    /// first: a block starts in the tile that holds it.
    #[inline]
    fn part_mut(&mut self, x: usize, y: usize, w: usize) -> &mut [T] {
        let (Some(x), Some(y)) = (x.checked_sub(self.left), y.checked_sub(self.top)) else {
            return &mut [];
        };
        let at = (y % BAND) * self.width;
        let x1 = (x + w).min(self.width);
        let band = self.bands.get_mut(y / BAND);
        band.and_then(|band| band.get_mut(at + x.min(x1)..at + x1))
            .unwrap_or_default()
    }

    /// The value of block (`x`, `y`), the default outside the grid.
    #[inline]
    pub(crate) fn get(&self, x: usize, y: usize) -> T {
        // A place before the first wraps to one past the last.
        let (x, y) = (x.wrapping_sub(self.left), y.wrapping_sub(self.top));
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
        let y = y.wrapping_sub(self.top);
        let at = (y % BAND) * self.width;
        let band = self.bands.get(y / BAND);
        band.and_then(|band| band.get(at..at + self.width))
            .unwrap_or_default()
    }

    /// Changes each value of the `w` by `h` blocks from (`x`, `y`) that the grid holds.
    #[inline]
    pub(crate) fn each(&mut self, x: usize, y: usize, w: usize, h: usize, f: impl Fn(&mut T)) {
        for row in y..(y + h).min(self.top + self.height) {
            for v in self.part_mut(x, row, w) {
                f(v);
            }
        }
    }

    /// Changes each value of `w` by `h` blocks from (`x`, `y`) that lie `1 << sub` blocks from
    /// one to the next, across and down: those a subsampled plane's blocks are held at.
    #[inline]
    pub(crate) fn spread(
        &mut self,
        [x, y]: [usize; 2],
        [w, h]: [usize; 2],
        sub: [usize; 2],
        f: impl Fn(&mut T),
    ) {
        for row in (y..y + (h << sub[1])).step_by(1 << sub[1]) {
            let values = self.part_mut(x, row, w << sub[0]);
            values.iter_mut().step_by(1 << sub[0]).for_each(&f);
        }
    }
}

#[cfg(test)]
mod tests;
