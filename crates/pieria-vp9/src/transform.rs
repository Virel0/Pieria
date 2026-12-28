//! The inverse transforms (8.7).

mod add;
#[cfg(any(test, feature = "twins"))]
pub(crate) mod book;
pub(crate) mod fast;
pub(crate) mod num;
pub(crate) mod reach;

use crate::picture::Sample;
use crate::simd::{Both, Lanes, Work};
use num::Num;

/// A 2D inverse transform, as work on numbers of whichever kind runs it.
pub(crate) struct Inverse<'a> {
    pub(crate) block: &'a mut [i32],
    /// The base 2 logarithm of its width.
    pub(crate) n: usize,
    pub(crate) tx_type: u8,
    pub(crate) lossless: bool,
    /// How many of its first rows hold numbers that aren't 0.
    pub(crate) rows: usize,
}

impl Work for Inverse<'_> {
    #[inline(always)]
    fn run<N: Num>(self, has: N::Has) {
        fast::inverse::<N>(
            has,
            self.block,
            self.n,
            (self.tx_type, self.lossless),
            self.rows,
        );
    }
}

/// Runs the 2D inverse transform `job` (8.7.2) of coefficients that add up to `sum`, signs
/// dropped: in 32 bits where they hold every product, else in 64.
pub(crate) fn inverse(job: Inverse<'_>, sum: u32) {
    if sum < reach::THIRTY_TWO {
        job.run::<i32>(());
    } else {
        job.run::<i64>(());
    }
}

/// A 2D inverse transform whose numbers 16 bits hold, added to the samples it is for.
pub(crate) struct InverseAdd<'a, 'd, T> {
    pub(crate) job: Inverse<'a>,
    /// The samples from the block's first on, rows `stride` apart.
    pub(crate) dst: &'d mut [T],
    pub(crate) stride: usize,
    /// The largest sample.
    pub(crate) max: i32,
}

impl<T: Sample> Both for InverseAdd<'_, '_, T> {
    #[inline(always)]
    fn run<V>(self, has: <V as Lanes>::Has)
    where
        V: Lanes + Num<Has = <V as Lanes>::Has>,
    {
        add::inverse_add::<V, T>(has, &self.job, (self.dst, self.stride), self.max);
    }
}
