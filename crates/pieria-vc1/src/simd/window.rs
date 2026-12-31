//! Rows of a plane as they lie in it: a few samples each, a stride apart, read and written in place.
//! The kernels take the rows of a block or around an edge with no copy between and one check for all
//! of them; this is the only code that reaches plane rows through a pointer (`docs/decisions/simd.md`;
//! `pieria-h264` and `pieria-vp8` have the same type).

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

    /// Has the processor fetch what is 64 samples past the start of row `i`, which a block to come
    /// is likely to read.
    #[inline(always)]
    pub(crate) fn fetch_ahead(&self, i: usize) {
        #[cfg(all(target_arch = "x86_64", not(miri)))]
        if let Some(sample) = self.plane.get(self.first + i * self.stride + 64) {
            use std::arch::x86_64::{_MM_HINT_T0, _mm_prefetch};
            // SAFETY: a hint about a sample the plane holds; it reads nothing the program sees.
            unsafe { _mm_prefetch::<_MM_HINT_T0>(std::ptr::from_ref(sample).cast()) };
        }
        #[cfg(not(all(target_arch = "x86_64", not(miri))))]
        let _ = i;
    }

    /// Row `i`; zeros for a row the window doesn't have.
    #[inline(always)]
    pub(crate) fn row(&self, i: usize) -> [u8; W] {
        self.part(i, 0)
    }
}

/// Eight rows of `width` samples of a plane, each `stride` after the one before, no two sharing a
/// sample: what the edges along or across them read and write.
pub(crate) struct Band<'a> {
    /// The plane. Rows 0 to 7 of `width` samples from `first`, `stride` apart, lie within it.
    plane: &'a mut [u8],
    first: usize,
    stride: usize,
    width: usize,
}

impl<'a> Band<'a> {
    /// The band of `plane` whose row 0 starts at `first`, or `None` where a row would pass the
    /// plane's end (or the sums a `usize`), or where rows would overlap.
    pub(crate) fn new(
        plane: &'a mut [u8],
        first: usize,
        stride: usize,
        width: usize,
    ) -> Option<Self> {
        let last = stride.checked_mul(7)?.checked_add(first)?;
        let fits = stride >= width && last.checked_add(width)? <= plane.len();
        fits.then_some(Self {
            plane,
            first,
            stride,
            width,
        })
    }

    /// The `M` samples of row `i` from its sample `at`; zeros for some the band doesn't have.
    #[inline(always)]
    pub(crate) fn part<const M: usize>(&self, i: usize, at: usize) -> [u8; M] {
        if i >= 8 || at.checked_add(M).is_none_or(|end| end > self.width) {
            return [0; M];
        }
        // SAFETY: the band was made only after checking that `first + 7 * stride + width` doesn't
        // overflow and is at most the plane's length; `i` is at most 7 and `at + M` at most
        // `width`, so the `M` samples from there are within the slice the band borrows.
        unsafe {
            self.plane
                .as_ptr()
                .add(self.first + i * self.stride + at)
                .cast::<[u8; M]>()
                .read()
        }
    }

    /// Writes `samples` over them; nothing where the band doesn't have them all.
    #[inline(always)]
    pub(crate) fn put<const M: usize>(&mut self, i: usize, at: usize, samples: [u8; M]) {
        if i >= 8 || at.checked_add(M).is_none_or(|end| end > self.width) {
            return;
        }
        // SAFETY: as for `part`, the samples are within the slice, which the band borrows mutably.
        unsafe {
            self.plane
                .as_mut_ptr()
                .add(self.first + i * self.stride + at)
                .cast::<[u8; M]>()
                .write(samples);
        }
    }
}

#[cfg(test)]
mod tests;
