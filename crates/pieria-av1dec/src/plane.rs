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
use crate::simd::cdef::{SIDE, Window, carry_bytes, carry_words};
use crate::simd::interp::Source;

mod grid;
mod seam;

pub(crate) use grid::{Cell, Grid};
use seam::Seam;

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
    /// Fills the rows `own` from `lines`, where they lie `stride` apart, but for the first two
    /// samples of each, which are those it had at `w`.
    fn carry(own: &mut [[Self; SIDE]], w: usize, lines: &[Self], stride: usize);
    /// The pool for planes of it.
    fn pool(pools: &Pools) -> &Pool<Self>;
    /// The samples `row`, whichever they are.
    fn either(row: &[Self]) -> Either<&[u8], &[u16]>;
    /// [`Sample::either`], to write.
    fn either_mut(row: &mut [Self]) -> Either<&mut [u8], &mut [u16]>;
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
    fn carry(own: &mut [[Self; SIDE]], w: usize, lines: &[Self], stride: usize) {
        carry_bytes(own, w, lines, stride);
    }

    fn pool(pools: &Pools) -> &Pool<Self> {
        &pools.bytes
    }

    #[inline(always)]
    fn either(row: &[Self]) -> Either<&[u8], &[u16]> {
        Either::Bytes(row)
    }

    #[inline(always)]
    fn either_mut(row: &mut [Self]) -> Either<&mut [u8], &mut [u16]> {
        Either::Bytes(row)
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
    fn carry(own: &mut [[Self; SIDE]], w: usize, lines: &[Self], stride: usize) {
        carry_words(own, w, lines, stride);
    }

    fn pool(pools: &Pools) -> &Pool<Self> {
        &pools.words
    }

    #[inline(always)]
    fn either(row: &[Self]) -> Either<&[u8], &[u16]> {
        Either::Words(row)
    }

    #[inline(always)]
    fn either_mut(row: &mut [Self]) -> Either<&mut [u8], &mut [u16]> {
        Either::Words(row)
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
    /// For a band of a plane, the lines it shares with the bands above and below it.
    seam: Seam<T>,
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
            seam: Seam::default(),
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
            seam: Seam::default(),
        })
    }

    /// Makes the lines before `line` final, as far as the plane holds them: they are others'
    /// to read from now on.
    pub(crate) fn publish(&mut self, line: usize) {
        let held = self.top + self.data.len() / self.width.max(1);
        let line = line.clamp(self.top, self.height.min(held));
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
            return self.seam.above(x, self.top.checked_sub(1) == Some(y), len);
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
        let width = self.width;
        let from = self.place(y).unwrap_or(usize::MAX).min(self.data.len());
        let mut rest = self.data.get_mut(from..).unwrap_or_default();
        // The iterator over chunks would divide by the width.
        (0..h).map_while(move |_| {
            let (row, after) = std::mem::take(&mut rest).split_at_mut_checked(width)?;
            rest = after;
            Some(row.get_mut(x..(x + w).min(width)).unwrap_or_default())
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

#[cfg(test)]
use grid::BAND;
#[cfg(test)]
mod tests;
