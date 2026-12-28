//! The inverse transforms (8.7).

#[cfg(any(test, feature = "twins"))]
pub(crate) mod book;
pub(crate) mod fast;
pub(crate) mod num;

use crate::simd::{self, Work};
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

/// Runs the 2D inverse transform `job` (8.7.2) for samples of `bit_depth` bits: in lanes of
/// 32 bits at 8 bits a sample, where every product of a conformant stream fits them, and in
/// 64 bits above.
pub(crate) fn inverse(job: Inverse<'_>, bit_depth: u32) {
    if bit_depth == 8 {
        simd::work(job);
    } else {
        job.run::<i64>(());
    }
}
