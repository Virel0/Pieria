//! Rows of a block where they lie in a slice, checked once to be there: so that a kernel
//! reads them without a check for each, which for a block's sums cost more than the sums
//! (`docs/decisions/simd.md`). The only code of the module that reads through a pointer.

/// Rows of `N` values, a row every `stride`, all of which a slice holds.
#[derive(Debug, Clone, Copy)]
pub(super) struct Held<'a, const N: usize, T = u8> {
    samples: &'a [T],
    stride: usize,
    /// The last row's number.
    last: usize,
}

impl<'a, const N: usize, T> Held<'a, N, T> {
    /// The first `count` rows of `samples`; none unless it holds them whole, or for no
    /// rows.
    #[inline]
    pub(super) fn new(samples: &'a [T], stride: usize, count: usize) -> Option<Self> {
        let last = count.checked_sub(1)?;
        let end = last.checked_mul(stride)?.checked_add(N)?;
        (end <= samples.len()).then_some(Self {
            samples,
            stride,
            last,
        })
    }

    /// Row `i`, or the last row for an `i` past it.
    #[inline(always)]
    pub(super) fn row(&self, i: usize) -> &'a [T; N] {
        let at = i.min(self.last) * self.stride;
        // SAFETY: `at` is at most `last * stride`, and `new` checked that the slice holds
        // `N` values from there; the fields are set nowhere else. An array is aligned as
        // its values are, and the reference lives no longer than the slice's borrow.
        unsafe { &*self.samples.as_ptr().add(at).cast::<[T; N]>() }
    }
}

#[cfg(test)]
mod tests {
    use super::Held;

    #[test]
    fn held_rows_are_those_of_the_slice_and_none_past_it() {
        let bytes: Vec<u8> = (0..=255).collect();
        // Five rows of 16 bytes every 20: the last ends at byte 96.
        let held = Held::<16>::new(&bytes[..96], 20, 5).unwrap();
        for i in 0..5 {
            assert_eq!(held.row(i)[..], bytes[i * 20..i * 20 + 16]);
        }
        // A row past the last is the last.
        assert_eq!(held.row(5), held.row(4));
        assert_eq!(held.row(usize::MAX), held.row(4));
        // One byte short, no rows, or sizes past any slice: none.
        assert!(Held::<16>::new(&bytes[..95], 20, 5).is_none());
        assert!(Held::<16>::new(&bytes, 20, 0).is_none());
        assert!(Held::<16>::new(&bytes, usize::MAX, 3).is_none());
        assert!(Held::<16>::new(&bytes, 1, usize::MAX).is_none());
        assert!(Held::<8>::new(&bytes[..8], 0, 9).is_some());
        assert!(Held::<8>::new(&bytes[..7], 0, 1).is_none());
        // Values of 16 bits, as the planes hold them.
        let words: Vec<u16> = (0..100).map(|i| i * 300).collect();
        let held = Held::<4, u16>::new(&words, 10, 10).unwrap();
        assert_eq!(held.row(9), &[27_000, 27_300, 27_600, 27_900]);
        assert!(Held::<4, u16>::new(&words, 10, 11).is_none());
    }
}
