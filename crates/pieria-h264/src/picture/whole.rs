//! A whole macroblock's places in the picture's grids written at once: a skipped, direct or
//! intra macroblock has one motion, or none, and no coefficients, and its rows of the grids
//! are then whole arrays, where its blocks' entries were written one by one.

use super::{Current, Split};

/// Writes `value` to the `N` rows of `N` blocks of the macroblock in column `x` and row `y` of
/// `grid`, whose rows are `w` macroblocks wide.
#[inline(always)]
fn fill<T: Copy, const N: usize>(grid: &mut [T], (x, y, w): (usize, usize, usize), value: T) {
    let (rows, _) = grid.as_chunks_mut::<N>();
    for row in 0..N {
        if let Some(blocks) = rows.get_mut((N * y + row) * w + x) {
            *blocks = [value; N];
        }
    }
}

impl Current {
    /// Gives all of macroblock `mb` one motion: reference indices `refs` and vectors `mv` of
    /// the two lists with the magnitudes `mvd` of their differences, and the pictures `pics` the
    /// references name.
    pub(crate) fn set_motion(
        &mut self,
        mb: usize,
        refs: [i8; 2],
        (mv, mvd): ([[i16; 2]; 2], [[u8; 2]; 2]),
        pics: [i32; 2],
    ) {
        let w = self.mbs_x;
        let (x, y) = self.column_row(mb);
        fill::<_, 4>(&mut self.motion.mv, (x, y, w), mv);
        fill::<_, 4>(&mut self.mvd, (x, y, w), mvd);
        fill::<_, 2>(&mut self.motion.refs, (x, y, w), refs);
        fill::<_, 2>(&mut self.motion.pics, (x, y, w), pics);
        let field = self.mbs.get_mut(mb).is_some_and(|m| {
            m.split = Split::Whole;
            m.field
        });
        if let Some(f) = self.motion.fields.get_mut(mb) {
            *f = field;
        }
    }

    /// Gives macroblock `mb` no coefficients and no intra modes of its own: every count 0,
    /// every mode 2 (DC), as its neighbours read them.
    pub(crate) fn set_bare(&mut self, mb: usize) {
        self.set_counts(mb, 0);
        self.set_modes(mb, 2);
    }

    /// Gives every block of macroblock `mb`, luma and chroma, the count `n`.
    pub(crate) fn set_counts(&mut self, mb: usize, n: u8) {
        let (x, y) = self.column_row(mb);
        fill::<_, 4>(&mut self.counts, (x, y, self.mbs_x), n);
        for grid in &mut self.chroma_counts {
            fill::<_, 2>(grid, (x, y, self.mbs_x), n);
        }
    }

    /// Gives every 4x4 block of macroblock `mb` the intra mode `mode`.
    pub(crate) fn set_modes(&mut self, mb: usize, mode: u8) {
        let (x, y) = self.column_row(mb);
        fill::<_, 4>(&mut self.modes, (x, y, self.mbs_x), mode);
    }
}
