//! Where the picture's macroblocks lie: in its grids, in its planes and in the rows held.

use super::{Current, Layout, held};

impl Current {
    /// The grid index of the macroblock at address `addr`: the address itself, or in an MBAFF
    /// frame its pair's place with the bottom macroblock a grid row below the top.
    pub(crate) fn grid(&self, addr: usize) -> usize {
        if !self.mbaff {
            return addr;
        }
        let (pair, w) = (addr / 2, self.mbs_x.max(1));
        (2 * (pair / w) + addr % 2) * w + pair % w
    }

    /// Where macroblock `g`'s samples lie in a plane of `width` samples a line and blocks of
    /// `n` samples (16 for luma, 8 for chroma): its first sample, and the distance between its
    /// lines; a field macroblock of an MBAFF frame takes every other line of its pair.
    pub(crate) fn place(&self, g: usize, width: usize, n: usize) -> (usize, usize) {
        let (x, row) = self.column_row(g);
        if self.mbaff && self.mb(g).field {
            let line = (row / 2) * 2 * n + row % 2;
            return (line * width + x * n, 2 * width);
        }
        (row * n * width + x * n, width)
    }

    /// [`Current::place_in`] within the planes as held: taken from the window's first row.
    #[inline]
    pub(crate) fn held_in<L: Layout>(&self, g: usize, width: usize, n: usize) -> (usize, usize) {
        let (at, stride) = self.place_in::<L>(g, width, n);
        (held(at, self.planes.base(width, n)), stride)
    }

    /// Holds the rows macroblock `mb` writes: its own, and in an MBAFF frame its pair's.
    #[inline]
    pub(crate) fn cover(&mut self, mb: usize) {
        self.enter(mb);
        if !self.planes.holds(mb) {
            self.cover_more(mb);
        }
    }

    /// What [`Current::cover`] does where the rows aren't held yet.
    #[inline(never)]
    fn cover_more(&mut self, mb: usize) {
        let (_, row) = self.column_row(mb);
        let end = if self.mbaff { (row | 1) + 1 } else { row + 1 };
        self.planes.cover(end);
    }

    /// Notes that macroblock `mb` is decoded next: its column and row are worked out here, by a
    /// division only where it doesn't follow the one before.
    #[inline]
    pub(crate) fn enter(&mut self, mb: usize) {
        let (last, x, y) = self.here;
        self.here = if mb == last {
            return;
        } else if mb == last + 1 && x + 1 < self.mbs_x {
            (mb, x + 1, y)
        } else {
            let (x, y) = self.column_row(mb);
            (mb, x, y)
        };
    }

    /// The column and the row of macroblock `mb` in the grid: known for the one being decoded
    /// ([`Current::enter`]), whose place is asked for a dozen times, worked out for others.
    #[inline(always)]
    pub(crate) fn column_row(&self, mb: usize) -> (usize, usize) {
        let (here, x, y) = self.here;
        if mb == here {
            debug_assert_eq!((x, y), (mb % self.mbs_x.max(1), mb / self.mbs_x.max(1)));
            return (x, y);
        }
        let w = self.mbs_x.max(1);
        (mb % w, mb / w)
    }

    /// The top-left 4x4 block of macroblock `mb` in the grid.
    #[inline(always)]
    pub(crate) fn first_block(&self, mb: usize) -> (usize, usize) {
        let (x, y) = self.column_row(mb);
        (4 * x, 4 * y)
    }

    /// [`Current::place`] in a picture of layout `L`: in raster order, by its address alone.
    #[inline]
    pub(crate) fn place_in<L: Layout>(&self, g: usize, width: usize, n: usize) -> (usize, usize) {
        if L::PAIRS {
            return self.place(g, width, n);
        }
        let (x, row) = self.column_row(g);
        (row * n * width + x * n, width)
    }
}
