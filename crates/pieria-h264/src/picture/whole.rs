//! A whole macroblock's places in the picture's grids written at once: a skipped, direct or
//! intra macroblock has one motion, or none, and no coefficients, and its rows of the grids
//! are then whole arrays, where its blocks' entries were written one by one.

use super::{Current, Split};

/// A macroblock's counts, luma and chroma, all 0.
pub(crate) const NO_COUNTS: u8 = 1;

/// A macroblock's intra modes all 2 (DC).
pub(crate) const DC_MODES: u8 = 2;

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

    /// Whether macroblock `mb`'s places in the grid of `kind` are bare already; they are from
    /// now on, for the caller to see to.
    #[inline(always)]
    fn was_bare(&mut self, mb: usize, kind: u8) -> bool {
        self.bare.get_mut(mb).is_some_and(|b| {
            let was = *b & kind != 0;
            *b |= kind;
            was
        })
    }

    /// Notes that macroblock `mb` writes its own values to its places in the grid of `kind`.
    #[inline(always)]
    pub(crate) fn not_bare(&mut self, mb: usize, kind: u8) {
        if let Some(b) = self.bare.get_mut(mb) {
            *b &= !kind;
        }
    }

    /// Gives macroblock `mb` no coefficients and no intra modes of its own: every count 0,
    /// every mode 2 (DC), as its neighbours read them.
    pub(crate) fn set_bare(&mut self, mb: usize) {
        self.no_counts(mb);
        self.dc_modes(mb);
    }

    /// Gives every block of macroblock `mb`, luma and chroma, the count 0.
    pub(crate) fn no_counts(&mut self, mb: usize) {
        if !self.was_bare(mb, NO_COUNTS) {
            self.set_counts(mb, 0);
        }
    }

    /// Gives every 4x4 block of macroblock `mb` the intra mode 2 (DC).
    pub(crate) fn dc_modes(&mut self, mb: usize) {
        if !self.was_bare(mb, DC_MODES) {
            let (x, y) = self.column_row(mb);
            fill::<_, 4>(&mut self.modes, (x, y, self.mbs_x), 2);
        }
    }

    /// Gives every block of macroblock `mb`, luma and chroma, the count `n`.
    pub(crate) fn set_counts(&mut self, mb: usize, n: u8) {
        let (x, y) = self.column_row(mb);
        fill::<_, 4>(&mut self.counts, (x, y, self.mbs_x), n);
        for grid in &mut self.chroma_counts {
            fill::<_, 2>(grid, (x, y, self.mbs_x), n);
        }
    }
}
