//! A vertical edge's lines as they lie in a plane: rows of a few samples, a stride apart, read
//! and written in place. The vector code filters such an edge from the plane and back, with no
//! copy between, and this is where it reaches the plane: the only code that reads and writes
//! plane rows in place through a pointer. The rows are checked to lie in the plane once, when
//! the window is made, and nothing else builds one.

/// `N` rows of `W` bytes of a plane, each `stride` after the one before, no two sharing a
/// byte.
pub(crate) struct Window<'a, const W: usize, const N: usize> {
    /// The plane. Rows `0..N` of `W` bytes from `first`, `stride` apart, lie within it.
    plane: &'a mut [u8],
    /// Where row 0 starts.
    first: usize,
    /// From one row's start to the next's.
    stride: usize,
}

impl<'a, const W: usize, const N: usize> Window<'a, W, N> {
    /// The window of `plane` whose row 0 starts at `first`, or `None` where a row would pass
    /// the plane's end (or the sums a `usize`), or where `stride` is below `W` and rows would
    /// overlap: with rows apart, the order they are written in can't matter.
    #[inline(always)]
    pub(crate) fn new(plane: &'a mut [u8], first: usize, stride: usize) -> Option<Self> {
        let last = N.checked_sub(1)?.checked_mul(stride)?.checked_add(first)?;
        (stride >= W && last.checked_add(W)? <= plane.len()).then_some(Self {
            plane,
            first,
            stride,
        })
    }

    /// Row `i`; zeros for a row the window doesn't have.
    #[inline(always)]
    pub(crate) fn row(&self, i: usize) -> [u8; W] {
        if i >= N {
            return [0; W];
        }
        // SAFETY: `new` checked that `first + (N - 1) * stride + W` doesn't overflow and is at
        // most the plane's length, and `i` is at most `N - 1`, so the `W` bytes from `first +
        // i * stride` are within the slice the window borrows. An array of bytes has alignment
        // 1 and any bytes are a value of it.
        unsafe {
            self.plane
                .as_ptr()
                .add(self.first + i * self.stride)
                .cast::<[u8; W]>()
                .read()
        }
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

#[cfg(test)]
mod tests;
