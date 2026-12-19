//! Rows of a plane as they lie in it: a few samples each, a stride apart, read and written in
//! place. The vector code filters an edge from the plane and back with no copy between, and a
//! predicted block is copied row by row from one plane to another; this is where both reach
//! the planes: the only code that reads and writes plane rows in place through a pointer. The
//! rows are checked to lie in the plane once, when the window is made, and nothing else
//! builds one.

use std::marker::PhantomData;
use std::ops::Deref;

/// `N` rows of `W` bytes of a plane, each `stride` after the one before, no two sharing a
/// byte. `P` is how the plane is borrowed: to read and write, or (`&[u8]`, by
/// [`Window::over`]) only to read, as a reference picture's rows are.
pub(crate) struct Window<'a, const W: usize, const N: usize, P = &'a mut [u8]> {
    /// The plane. Rows `0..N` of `W` bytes from `first`, `stride` apart, lie within it.
    plane: P,
    /// Where row 0 starts.
    first: usize,
    /// From one row's start to the next's.
    stride: usize,
    /// The plane is borrowed for `'a`, whichever way.
    borrowed: PhantomData<&'a [u8]>,
}

/// Whether `N` rows of `W` bytes, `stride` apart from `first`, lie within `len` bytes with no
/// two sharing a byte; not where a sum would pass a `usize`.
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

impl<'a, const W: usize, const N: usize> Window<'a, W, N> {
    /// The window of `plane` whose row 0 starts at `first`, or `None` where a row would pass
    /// the plane's end (or the sums a `usize`), or where `stride` is below `W` and rows would
    /// overlap: with rows apart, the order they are written in can't matter.
    #[inline(always)]
    pub(crate) fn new(plane: &'a mut [u8], first: usize, stride: usize) -> Option<Self> {
        fits::<W, N>(plane.len(), first, stride).then_some(Self {
            plane,
            first,
            stride,
            borrowed: PhantomData,
        })
    }

    /// Writes `bytes` over row `i` from its byte `at`; nothing where they wouldn't fit the row
    /// or the window doesn't have it.
    #[inline(always)]
    pub(crate) fn put<const M: usize>(&mut self, i: usize, at: usize, bytes: [u8; M]) {
        if i >= N || at.checked_add(M).is_none_or(|end| end > W) {
            return;
        }
        // SAFETY: as for `row`, the `W` bytes of row `i` are within the slice, which the window
        // borrows mutably, and `at + M` is at most `W`, so the `M` bytes written are too. An
        // array of bytes has alignment 1.
        unsafe {
            self.plane
                .as_mut_ptr()
                .add(self.first + i * self.stride + at)
                .cast::<[u8; M]>()
                .write(bytes);
        }
    }
}

impl<'a, const W: usize, const N: usize> Window<'a, W, N, &'a [u8]> {
    /// [`Window::new`] over a plane that is only read.
    #[inline(always)]
    pub(crate) fn over(plane: &'a [u8], first: usize, stride: usize) -> Option<Self> {
        fits::<W, N>(plane.len(), first, stride).then_some(Self {
            plane,
            first,
            stride,
            borrowed: PhantomData,
        })
    }
}

impl<const W: usize, const N: usize, P: Deref<Target = [u8]>> Window<'_, W, N, P> {
    /// Row `i`; zeros for a row the window doesn't have.
    #[inline(always)]
    pub(crate) fn row(&self, i: usize) -> [u8; W] {
        if i >= N {
            return [0; W];
        }
        // SAFETY: the window was made only after checking that `first + (N - 1) * stride + W`
        // doesn't overflow and is at most the plane's length, and `i` is at most `N - 1`, so
        // the `W` bytes from `first + i * stride` are within the slice the window borrows. An
        // array of bytes has alignment 1 and any bytes are a value of it.
        unsafe {
            self.plane
                .as_ptr()
                .add(self.first + i * self.stride)
                .cast::<[u8; W]>()
                .read()
        }
    }

    /// The `M` bytes of row `i` from its byte `at`; zeros where they wouldn't lie in the row
    /// or the window doesn't have it.
    #[inline(always)]
    pub(crate) fn part<const M: usize>(&self, i: usize, at: usize) -> [u8; M] {
        if i >= N || at.checked_add(M).is_none_or(|end| end > W) {
            return [0; M];
        }
        // SAFETY: as for `row`, the `W` bytes of row `i` are within the slice the window
        // borrows, and `at + M` is at most `W`, so the `M` bytes read are too. An array of
        // bytes has alignment 1 and any bytes are a value of it.
        unsafe {
            self.plane
                .as_ptr()
                .add(self.first + i * self.stride + at)
                .cast::<[u8; M]>()
                .read()
        }
    }
}

#[cfg(test)]
mod tests;
