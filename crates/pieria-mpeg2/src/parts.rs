//! The parts `pieria-mpeg4` shares: MPEG-4 Part 2 has the same kind of codes and the same
//! transform, whose exact rounding is `docs/decisions/mpeg2-idct.md`'s.

pub use crate::bits::{Bits, Window};
pub use crate::predict::{Target, View};
pub use crate::quarter::Quarter;
pub use crate::vlc::Vlc;

use crate::block::Block;
use crate::reconstruct::residual;
use crate::simd::Dest;

/// Predicts a block `W` samples wide, 8 or 16, from `src` at (x, y), every sample it reads inside
/// the plane: `flags` says whether half a sample to the right, half a line down, and whether to
/// average with what `t` holds. Means of samples round down with `DOWN`.
#[inline]
pub fn predict<const W: usize, const DOWN: bool>(
    src: &View<'_>,
    (x, y): (usize, usize),
    flags: (bool, bool, bool),
    t: &mut Target<'_>,
) {
    crate::simd::lines::<W, DOWN>(src, x, y, flags, t);
}

/// [`predict`] for two blocks 8 samples wide at the same place in two planes of the same shape.
#[inline]
pub fn predict_pair<const DOWN: bool>(
    src: [&View<'_>; 2],
    (x, y): (usize, usize),
    flags: (bool, bool, bool),
    t: [&mut Target<'_>; 2],
) {
    crate::simd::lines_pair::<DOWN>(src, x, y, flags, t);
}

/// Predicts a block `W` samples wide, 8 or 16, and 8 or 16 lines high, moved from (x, y) of `src` by
/// quarters of a sample: it reads one sample and one line more than that, those of them that it
/// needs inside the plane.
#[inline]
pub fn predict_quarter<const W: usize>(
    src: &View<'_>,
    at: (usize, usize),
    by: Quarter,
    t: &mut Target<'_>,
) {
    crate::simd::quarter::<W>(src, at, by, t);
}

/// A block's coefficients `F[v][u]`, put in and then transformed.
#[derive(Debug)]
pub struct Residual {
    block: Block,
    samples: [i32; 64],
}

impl Default for Residual {
    fn default() -> Self {
        Self {
            block: Block::default(),
            samples: [0; 64],
        }
    }
}

impl Residual {
    /// Puts coefficients, each a place (`8 * v + u`) that holds none yet and a value from -2048 to
    /// 2047.
    #[inline(always)]
    pub fn put(&mut self, coefficients: impl Iterator<Item = (u8, i32)>) {
        self.block.fill(coefficients);
    }

    /// Flips the lowest bit of the coefficient at (7, 7), as mismatch control does.
    #[inline]
    pub fn flip_last(&mut self) {
        self.block.flip_last_filled();
        self.block.note();
    }

    /// Adds the block's inverse DCT, saturated to [-256, 255], to the 8 lines of `data` from
    /// `offset`, `stride` apart, or for an `intra` block puts it there, saturated to samples. Then
    /// the block is empty again.
    #[inline]
    pub fn add(&mut self, data: &mut [u8], offset: usize, stride: usize, intra: bool) {
        let mut dest = Dest {
            data,
            offset,
            stride,
            intra,
        };
        residual(&self.block, &mut self.samples, &mut dest);
        self.block.clear();
    }
}
