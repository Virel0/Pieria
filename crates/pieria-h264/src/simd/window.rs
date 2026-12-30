//! Rows of a plane as they lie in it: a few samples each, a stride apart, read and written in
//! place. The vector code filters an edge from the plane and back with no copy between, and a
//! predicted block is copied row by row from one plane to another; this is where both reach
//! the planes: the only code that reads and writes plane rows in place through a pointer. The
//! rows are checked to lie in the plane once, when the window is made, and nothing else
//! builds one.

use std::marker::PhantomData;
use std::ops::Deref;

use crate::sample::Sample;

/// `N` rows of `W` samples of a plane, each `stride` after the one before, no two sharing a
/// sample. A sample is a byte, or two bytes above 8 bits: any `Copy` number. `P` is how the plane is borrowed: to read and write, or (`&[S]`, by
/// [`Window::over`]) only to read, as a reference picture's rows are.
pub(crate) struct Window<'a, const W: usize, const N: usize, P = &'a mut [u8]> {
    /// The plane. Rows `0..N` of `W` samples from `first`, `stride` apart, lie within it.
    plane: P,
    /// Where row 0 starts.
    first: usize,
    /// From one row's start to the next's.
    stride: usize,
    /// The plane is borrowed for `'a`, whichever way.
    borrowed: PhantomData<&'a ()>,
}

/// Whether `N` rows of `W` samples, `stride` apart from `first`, lie within `len` samples with
/// no two sharing a sample; not where a sum would pass a `usize`.
#[inline(always)]
fn fits<const W: usize, const N: usize>(len: usize, first: usize, stride: usize) -> bool {
    let last = N
        .checked_sub(1)
        .and_then(|n| n.checked_mul(stride))
        .and_then(|n| n.checked_add(first));
    stride >= W
        && last
            .and_then(|last| last.checked_add(W))
            .is_some_and(|end| end <= len)
}

impl<'a, S: Sample, const W: usize, const N: usize> Window<'a, W, N, &'a mut [S]> {
    /// The window of `plane` whose row 0 starts at `first`, or `None` where a row would pass
    /// the plane's end (or the sums a `usize`), or where `stride` is below `W` and rows would
    /// overlap: with rows apart, the order they are written in can't matter.
    #[inline(always)]
    pub(crate) fn new(plane: &'a mut [S], first: usize, stride: usize) -> Option<Self> {
        fits::<W, N>(plane.len(), first, stride).then_some(Self {
            plane,
            first,
            stride,
            borrowed: PhantomData,
        })
    }

    /// Writes `samples` over row `i` from its sample `at`; nothing where they wouldn't fit the row
    /// or the window doesn't have it.
    #[inline(always)]
    pub(crate) fn put<const M: usize>(&mut self, i: usize, at: usize, samples: [S; M]) {
        if i >= N || at.checked_add(M).is_none_or(|end| end > W) {
            return;
        }
        // SAFETY: as for `row`, the `W` samples of row `i` are within the slice, which the window
        // borrows mutably, and `at + M` is at most `W`, so the `M` written are too. The
        // plane's samples are aligned as `S` asks, which is all an array of them asks.
        unsafe {
            self.plane
                .as_mut_ptr()
                .add(self.first + i * self.stride + at)
                .cast::<[S; M]>()
                .write(samples);
        }
    }
}

impl<'a, S: Sample, const W: usize, const N: usize> Window<'a, W, N, &'a [S]> {
    /// [`Window::new`] over a plane that is only read.
    #[inline(always)]
    pub(crate) fn over(plane: &'a [S], first: usize, stride: usize) -> Option<Self> {
        fits::<W, N>(plane.len(), first, stride).then_some(Self {
            plane,
            first,
            stride,
            borrowed: PhantomData,
        })
    }
}

impl<S: Sample, const W: usize, const N: usize, P: Deref<Target = [S]>> Window<'_, W, N, P> {
    /// Row `i`; zeros for a row the window doesn't have.
    #[inline(always)]
    pub(crate) fn row(&self, i: usize) -> [S; W] {
        self.part(i, 0)
    }

    /// The `M` samples of row `i` from its sample `at`; zeros where the row doesn't have them all
    /// or the window doesn't have the row.
    #[inline(always)]
    pub(crate) fn part<const M: usize>(&self, i: usize, at: usize) -> [S; M] {
        if i >= N || at.checked_add(M).is_none_or(|end| end > W) {
            return [S::default(); M];
        }
        // SAFETY: the window was made only after checking that `first + (N - 1) * stride + W`
        // doesn't overflow and is at most the plane's length, `i` is at most `N - 1` and
        // `at + M` at most `W`, so the `M` samples from `first + i * stride + at` are within the
        // slice the window borrows, which holds values of `S` aligned as `S` asks: an array of
        // them asks no more.
        unsafe {
            self.plane
                .as_ptr()
                .add(self.first + i * self.stride + at)
                .cast::<[S; M]>()
                .read()
        }
    }
}

#[cfg(test)]
mod tests;
