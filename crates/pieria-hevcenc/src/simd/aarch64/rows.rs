//! Rows of a block as they lie in a plane that is only read, checked once: the only code here
//! that reads a plane's rows through a pointer (`docs/decisions/simd.md`).

use crate::pixels::Lines;

/// `N` rows of `W` samples, each `stride` after the one before.
pub(super) struct Rows<'a, S, const W: usize, const N: usize> {
    /// The samples. Rows `0..N` of `W`, `stride` apart from the first sample on, lie within.
    data: &'a [S],
    /// From one row's start to the next's.
    stride: usize,
}

impl<'a, S, const W: usize, const N: usize> Rows<'a, S, W, N> {
    /// The rows from sample `x` of line `y` of `lines` on, or `None` where one would pass their
    /// end.
    #[inline(always)]
    pub(super) fn of(lines: Lines<'a, S>, [x, y]: [usize; 2]) -> Option<Self> {
        let first = y.checked_mul(lines.stride)?.checked_add(x)?;
        let data = lines.data.get(first..)?;
        let last = N.checked_sub(1)?.checked_mul(lines.stride)?;
        (last.checked_add(W)? <= data.len()).then_some(Self {
            data,
            stride: lines.stride,
        })
    }

    /// Row `i`, or the last if there are fewer.
    #[inline(always)]
    pub(super) fn row(&self, i: usize) -> &'a [S; W] {
        let i = i.min(N - 1);
        // SAFETY: `of`, the only place that makes one, checked that `(N - 1) * stride + W` doesn't
        // overflow and is at most the slice's length, and `i` is at most `N - 1`: the `W` samples
        // from `i * stride` on are within the slice, which is borrowed for `'a`, and an array of
        // `S` asks for no more alignment than `S`.
        unsafe { &*self.data.as_ptr().add(i * self.stride).cast::<[S; W]>() }
    }
}

#[cfg(test)]
mod tests {
    use super::Rows;
    use crate::pixels::Lines;

    #[test]
    fn rows_are_there_whole_or_not_at_all() {
        let data: Vec<u16> = (0..40).collect();
        let lines = Lines::from(&data, 11, [0; 2]);
        let rows = Rows::<_, 4, 3>::of(lines, [3, 1]).unwrap();
        assert_eq!([0, 1, 2].map(|i| rows.row(i)[0]), [14, 25, 36]);
        assert_eq!(rows.row(2), &[36, 37, 38, 39]);
        assert_eq!(rows.row(9), rows.row(2));
        // A sample too far, a line too many, and sums past a `usize`.
        assert!(Rows::<_, 4, 3>::of(lines, [4, 1]).is_none());
        assert!(Rows::<_, 4, 4>::of(lines, [0, 1]).is_none());
        assert!(Rows::<_, 4, 1>::of(lines, [0, usize::MAX]).is_none());
        let far = Lines {
            data: &data[..],
            stride: usize::MAX,
        };
        assert!(Rows::<_, 4, 3>::of(far, [0; 2]).is_none());
        assert!(Rows::<_, 4, 1>::of(far, [0; 2]).is_some());
    }
}
