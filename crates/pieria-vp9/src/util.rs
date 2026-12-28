//! Small helpers: table lookups that can't reach outside their table, and the rounding
//! functions of the specification (4.6).

/// Entry `i` of `table`, the default value outside it.
#[inline(always)]
pub(crate) fn at<T: Copy + Default>(table: &[T], i: usize) -> T {
    table.get(i).copied().unwrap_or_default()
}

/// Entry `i` of `table` as a `usize`, 0 outside it.
#[inline(always)]
pub(crate) fn idx<T: Copy + Default + Into<usize>>(table: &[T], i: usize) -> usize {
    at(table, i).into()
}

/// Sets entry `i` of `table`, if it has one.
#[inline(always)]
pub(crate) fn put<T>(table: &mut [T], i: usize, value: T) {
    if let Some(slot) = table.get_mut(i) {
        *slot = value;
    }
}

/// Adds one to entry `i` of `counts`, if it has one.
#[inline(always)]
pub(crate) fn bump(counts: &mut [u32], i: usize) {
    if let Some(count) = counts.get_mut(i) {
        *count = count.wrapping_add(1);
    }
}

/// Adds one to entry `j` of row `i` of `counts`, if it has one.
#[inline(always)]
pub(crate) fn bump_at<const N: usize>(counts: &mut [[u32; N]], i: usize, j: usize) {
    if let Some(row) = counts.get_mut(i) {
        bump(row, j);
    }
}

/// `Clip3( low, high, x )` (4.6), which holds where `low` is above `high` too.
#[inline(always)]
pub(crate) fn clip3(low: i32, high: i32, x: i32) -> i32 {
    if x < low {
        low
    } else if x > high {
        high
    } else {
        x
    }
}

/// A value to stand for an entry outside a table of tables, so that a row can be borrowed
/// without a check at every use.
pub(crate) trait Fallback: 'static {
    /// The value.
    const FALLBACK: &'static Self;
}

/// A fallback for a kind of number and for the tables of it this crate borrows rows of.
macro_rules! fallback {
    ($($kind:ty: $zero:expr),*) => {$(
        impl Fallback for $kind {
            const FALLBACK: &'static Self = &$zero;
        }

        impl<const A: usize> Fallback for [$kind; A] {
            const FALLBACK: &'static Self = &[$zero; A];
        }

        impl<const A: usize, const B: usize> Fallback for [[$kind; A]; B] {
            const FALLBACK: &'static Self = &[[$zero; A]; B];
        }

        impl<const A: usize, const B: usize, const C: usize> Fallback for [[[$kind; A]; B]; C] {
            const FALLBACK: &'static Self = &[[[$zero; A]; B]; C];
        }

        impl<const A: usize, const B: usize, const C: usize, const D: usize> Fallback
            for [[[[$kind; A]; B]; C]; D]
        {
            const FALLBACK: &'static Self = &[[[[$zero; A]; B]; C]; D];
        }

        impl<const A: usize, const B: usize, const C: usize, const D: usize, const E: usize>
            Fallback for [[[[[$kind; A]; B]; C]; D]; E]
        {
            const FALLBACK: &'static Self = &[[[[[$zero; A]; B]; C]; D]; E];
        }
    )*};
}

fallback!(u8: 0, u16: 0, u32: 0, i8: 0, i16: 0, i32: 0, bool: false);

/// Row `i` of `table`; a row of zeros outside it.
#[inline(always)]
pub(crate) fn row<T: Fallback>(table: &[T], i: usize) -> &T {
    table.get(i).unwrap_or(T::FALLBACK)
}

/// The first of `pair` for `i` 0, the second for any other.
#[inline(always)]
pub(crate) fn pair<T: Copy>(pair: &[T; 2], i: usize) -> T {
    if i == 0 { pair[0] } else { pair[1] }
}

/// Adds one to entry `k` of row `j` of table `i` of `counts`, if it has one.
#[inline(always)]
pub(crate) fn bump_in<const N: usize, const M: usize>(
    counts: &mut [[[u32; N]; M]],
    [i, j, k]: [usize; 3],
) {
    if let Some(table) = counts.get_mut(i) {
        bump_at(table, j, k);
    }
}
