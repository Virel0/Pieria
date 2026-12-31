//! Lines of a plane as they lie in it, some samples of each: where the vector code reads and writes
//! a prediction's lines, and the only code here that does so through a pointer. That the lines
//! lie in the plane is checked once, when the rows are made, and nothing else makes them
//! (`docs/decisions/simd.md`).

use std::marker::PhantomData;
use std::ops::Deref;

/// `count` rows of `W` samples of a plane, each `stride` after the one before, no two sharing a
/// sample. `P` is how the plane is borrowed: to read, or to write too.
pub(super) struct Rows<'a, const W: usize, P = &'a [u8]> {
    /// The plane. `count` rows of `W` samples from `first`, `stride` apart, lie within it.
    plane: P,
    first: usize,
    stride: usize,
    count: usize,
    /// The plane is borrowed for `'a`, whichever way.
    borrowed: PhantomData<&'a ()>,
}

/// Whether `count` rows of `W` samples, `stride` apart from `first`, lie within `len` samples
/// with no two sharing one; not where a sum would pass a `usize`.
#[inline(always)]
fn fits<const W: usize>(len: usize, first: usize, stride: usize, count: usize) -> bool {
    let last = count
        .checked_sub(1)
        .and_then(|n| n.checked_mul(stride))
        .and_then(|n| n.checked_add(first));
    let end = last.and_then(|last| last.checked_add(W));
    stride >= W && end.is_some_and(|end| end <= len)
}

impl<'a, const W: usize> Rows<'a, W, &'a [u8]> {
    /// `count` rows of `plane` from `first`, or `None` where one would pass the plane's end, where
    /// `stride` is below `W`, or for no rows.
    #[inline(always)]
    pub(super) fn over(plane: &'a [u8], first: usize, stride: usize, count: usize) -> Option<Self> {
        fits::<W>(plane.len(), first, stride, count).then_some(Self {
            plane,
            first,
            stride,
            count,
            borrowed: PhantomData,
        })
    }
}

impl<'a, const W: usize> Rows<'a, W, &'a mut [u8]> {
    /// [`Rows::over`], to write too.
    #[inline(always)]
    pub(super) fn new(
        plane: &'a mut [u8],
        first: usize,
        stride: usize,
        count: usize,
    ) -> Option<Self> {
        fits::<W>(plane.len(), first, stride, count).then_some(Self {
            plane,
            first,
            stride,
            count,
            borrowed: PhantomData,
        })
    }

    /// Writes `samples` over row `i`; nothing where there is no such row.
    #[inline(always)]
    pub(super) fn put(&mut self, i: usize, samples: [u8; W]) {
        if i >= self.count {
            return;
        }
        // SAFETY: as for `row`, the `W` samples of row `i` are within the slice, which the rows
        // borrow mutably, and an array of bytes may lie anywhere.
        unsafe {
            let at = self.plane.as_mut_ptr().add(self.first + i * self.stride);
            at.cast::<[u8; W]>().write(samples);
        }
    }
}

impl<const W: usize, P: Deref<Target = [u8]>> Rows<'_, W, P> {
    /// Row `i`; zeros where there is no such row.
    #[inline(always)]
    pub(super) fn row(&self, i: usize) -> [u8; W] {
        self.part(i, 0)
    }

    /// The `M` samples of row `i` from its `at`th on; zeros where it hasn't them or there is no
    /// such row.
    #[inline(always)]
    pub(super) fn part<const M: usize>(&self, i: usize, at: usize) -> [u8; M] {
        if i >= self.count || M > W || at > W - M {
            return [0; M];
        }
        // SAFETY: the rows were made only after checking that `first + (count - 1) * stride + W`
        // doesn't overflow and is at most the plane's length; `i` is at most `count - 1` and
        // `at + M` at most `W`, so the `M` samples from `first + i * stride + at` are within the
        // slice the rows borrow. An array of bytes may lie anywhere.
        unsafe {
            let at = self.first + i * self.stride + at;
            self.plane.as_ptr().add(at).cast::<[u8; M]>().read()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Rows;

    #[test]
    fn rows_are_those_of_the_plane() {
        let mut plane: Vec<u8> = (0..40).collect();
        let rows = Rows::<8>::over(&plane, 3, 9, 4).unwrap();
        assert_eq!(rows.row(0), [3, 4, 5, 6, 7, 8, 9, 10]);
        assert_eq!(rows.row(3), [30, 31, 32, 33, 34, 35, 36, 37]);
        assert_eq!(rows.row(4), [0; 8]);
        assert_eq!(rows.part(3, 5), [35, 36, 37]);
        assert_eq!(rows.part(3, 6), [0; 3]);
        assert_eq!(rows.part(4, 0), [0; 3]);
        assert_eq!(rows.part(0, 0), [0; 9]);
        let mut rows = Rows::<8, &mut [u8]>::new(&mut plane, 5, 9, 4).unwrap();
        rows.put(3, [1; 8]);
        rows.put(4, [2; 8]);
        assert_eq!(rows.row(3), [1; 8]);
        assert_eq!(plane[30..], [30, 31, 1, 1, 1, 1, 1, 1, 1, 1]);
    }

    #[test]
    fn there_are_none_past_the_plane() {
        let plane = [0; 40];
        assert!(Rows::<8>::over(&plane, 5, 9, 4).is_some());
        for (first, stride, count) in [
            (6, 9, 4),
            (5, 9, 5),
            (5, 10, 4),
            (0, 7, 2),
            (0, 8, 0),
            (usize::MAX - 3, 8, 1),
            (0, usize::MAX, 2),
            (0, usize::MAX / 2, 4),
        ] {
            assert!(
                Rows::<8>::over(&plane, first, stride, count).is_none(),
                "{first} {stride} {count}"
            );
        }
    }
}
