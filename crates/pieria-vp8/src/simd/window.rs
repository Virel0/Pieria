//! Rows of a plane as they lie in it: a few samples each, a stride apart, read and written in place.
//! The kernels take the rows of a block or around an edge with no copy between and one check for all
//! of them; this is the only code that reaches plane rows through a pointer (`docs/decisions/simd.md`;
//! `pieria-h264` has the same type).

use std::ops::Deref;

/// Some rows of `W` samples of a plane, each `stride` after the one before, no two sharing a sample.
/// `P` is how the plane is borrowed: to read and write, or (`&[u8]`, by [`Window::over`]) only to
/// read.
pub(crate) struct Window<P, const W: usize> {
    /// The plane. Rows `0..rows` of `W` samples from `first`, `stride` apart, lie within it.
    plane: P,
    /// Where row 0 starts.
    first: usize,
    /// From one row's start to the next's.
    stride: usize,
    rows: usize,
}

/// Whether `rows` rows of `W` samples, `stride` apart from `first`, lie within `len` samples with no two
/// sharing a sample; not where a sum would pass a `usize`, nor for no rows.
#[inline(always)]
fn fits<const W: usize>(len: usize, first: usize, stride: usize, rows: usize) -> bool {
    let last = rows
        .checked_sub(1)
        .and_then(|n| n.checked_mul(stride))
        .and_then(|n| n.checked_add(first));
    stride >= W
        && last
            .and_then(|last| last.checked_add(W))
            .is_some_and(|end| end <= len)
}

impl<'a, const W: usize> Window<&'a mut [u8], W> {
    /// The window of `plane` whose row 0 starts at `first`, or `None` where a row would pass the
    /// plane's end (or the sums a `usize`), or where `stride` is below `W` and rows would overlap.
    #[inline(always)]
    pub(crate) fn new(
        plane: &'a mut [u8],
        first: usize,
        stride: usize,
        rows: usize,
    ) -> Option<Self> {
        fits::<W>(plane.len(), first, stride, rows).then_some(Self {
            plane,
            first,
            stride,
            rows,
        })
    }

    /// Writes `samples` over row `i` from its sample `at`; nothing where they wouldn't fit the row or the
    /// window doesn't have it.
    #[inline(always)]
    pub(crate) fn put<const M: usize>(&mut self, i: usize, at: usize, samples: [u8; M]) {
        if i >= self.rows || at.checked_add(M).is_none_or(|end| end > W) {
            return;
        }
        // SAFETY: as for `row`, the `W` samples of row `i` are within the slice, which the window
        // borrows mutably, and `at + M` is at most `W`, so the `M` written are too.
        unsafe {
            self.plane
                .as_mut_ptr()
                .add(self.first + i * self.stride + at)
                .cast::<[u8; M]>()
                .write(samples);
        }
    }
}

impl<'a, const W: usize> Window<&'a [u8], W> {
    /// [`Window::new`] over a plane that is only read.
    #[inline(always)]
    pub(crate) fn over(plane: &'a [u8], first: usize, stride: usize, rows: usize) -> Option<Self> {
        fits::<W>(plane.len(), first, stride, rows).then_some(Self {
            plane,
            first,
            stride,
            rows,
        })
    }
}

impl<const W: usize, P: Deref<Target = [u8]>> Window<P, W> {
    /// The `M` samples of row `i` from its sample `at`; zeros for some the window doesn't have.
    #[inline(always)]
    pub(crate) fn part<const M: usize>(&self, i: usize, at: usize) -> [u8; M] {
        if i >= self.rows || at.checked_add(M).is_none_or(|end| end > W) {
            return [0; M];
        }
        // SAFETY: the window was made only after checking that `first + (rows - 1) * stride + W`
        // doesn't overflow and is at most the plane's length; `i` is at most `rows - 1` and `at + M`
        // at most `W`, so the `M` samples from `first + i * stride + at` are within the slice the
        // window borrows.
        unsafe {
            self.plane
                .as_ptr()
                .add(self.first + i * self.stride + at)
                .cast::<[u8; M]>()
                .read()
        }
    }

    /// Has the processor fetch what is 64 samples past the start of row `i`, which a block to come reads.
    #[inline(always)]
    pub(crate) fn fetch_ahead(&self, i: usize) {
        let at = self.first.wrapping_add(i.wrapping_mul(self.stride));
        let _ahead = self.plane.as_ptr().wrapping_add(at.wrapping_add(64));
        #[cfg(target_arch = "x86_64")]
        {
            use std::arch::x86_64::{_MM_HINT_T0, _mm_prefetch};
            // SAFETY: a hint, which reads nothing and may be given any address.
            unsafe { _mm_prefetch::<_MM_HINT_T0>(_ahead.cast()) };
        }
    }

    /// Row `i`; zeros for a row the window doesn't have.
    #[inline(always)]
    pub(crate) fn row(&self, i: usize) -> [u8; W] {
        self.part(i, 0)
    }
}

#[cfg(test)]
mod tests;
