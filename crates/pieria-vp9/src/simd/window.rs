//! Rows of a plane as they lie in it: a few samples each, a stride apart, read and
//! written in place. The loop filter takes the rows around an edge from the plane and gives
//! them back with no copy between and one check for all of them; this is the only code that
//! reaches plane rows in place through a pointer (`docs/decisions/simd.md`; `pieria-h264` has
//! the same type).

/// `N` rows of `W` samples of a plane, each `stride` after the one before, no two sharing a
/// sample.
pub(crate) struct Window<'a, const W: usize, const N: usize, T = u8> {
    /// The plane. Rows `0..N` of `W` samples from `first`, `stride` apart, lie within it.
    plane: &'a mut [T],
    /// Where row 0 starts.
    first: usize,
    /// From one row's start to the next's.
    stride: usize,
}

impl<'a, const W: usize, const N: usize> Window<'a, W, N> {
    /// [`Window::over`] a plane of 8 bits a sample.
    #[inline(always)]
    pub(crate) fn new(plane: &'a mut [u8], first: usize, stride: usize) -> Option<Self> {
        Self::over(plane, first, stride)
    }
}

impl<'a, const W: usize, const N: usize, T: Copy + Default> Window<'a, W, N, T> {
    /// The window of `plane` whose row 0 starts at `first`, or `None` where a row would pass
    /// the plane's end (or the sums a `usize`), or where `stride` is below `W` and rows would
    /// overlap.
    #[inline(always)]
    pub(crate) fn over(plane: &'a mut [T], first: usize, stride: usize) -> Option<Self> {
        let last = N
            .checked_sub(1)
            .and_then(|n| n.checked_mul(stride))
            .and_then(|n| n.checked_add(first));
        let end = last.and_then(|last| last.checked_add(W));
        let fits = stride >= W && end.is_some_and(|end| end <= plane.len());
        fits.then_some(Self {
            plane,
            first,
            stride,
        })
    }

    /// Row `i`; zeros for a row the window doesn't have.
    #[inline(always)]
    pub(crate) fn row(&self, i: usize) -> [T; W] {
        if i >= N {
            return [T::default(); W];
        }
        // SAFETY: the window was made only after checking that `first + (N - 1) * stride + W`
        // doesn't overflow and is at most the plane's length, and `i` is at most `N - 1`, so
        // the `W` samples from `first + i * stride` are within the slice the window borrows.
        // The array is aligned as its samples are.
        unsafe {
            self.plane
                .as_ptr()
                .add(self.first + i * self.stride)
                .cast::<[T; W]>()
                .read()
        }
    }

    /// Writes `samples` over row `i` from its sample `at`; nothing where they wouldn't fit the
    /// row or the window doesn't have it.
    #[inline(always)]
    pub(crate) fn put<const M: usize>(&mut self, i: usize, at: usize, samples: [T; M]) {
        if i >= N || at.checked_add(M).is_none_or(|end| end > W) {
            return;
        }
        // SAFETY: as for `row`, the `W` samples of row `i` are within the slice, which the window
        // borrows mutably, and `at + M` is at most `W`, so the `M` written are too.
        unsafe {
            self.plane
                .as_mut_ptr()
                .add(self.first + i * self.stride + at)
                .cast::<[T; M]>()
                .write(samples);
        }
    }
}

#[cfg(test)]
mod tests;
