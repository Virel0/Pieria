//! The blocks just outside a macroblock, left of each of its rows of blocks and above each of
//! its columns: where they are in the picture's grids, if they are there. A block's contexts
//! ask for them block after block (CAVLC's `nC`, 9.2.1; CABAC's `coded_block_flag`,
//! 9.3.3.1.1.9), and unlike a search from a location (6.4.11.4) these start from what a
//! macroblock knows of itself: in raster order the macroblock beside it holds them, and one
//! look at its slice says whether they are there; in an MBAFF frame the answer is kept while
//! the macroblock is decoded ([`crate::neighbours::Seen`]) and found once.

use super::plain::Side;
use super::{Current, Layout, MbInfo};
use crate::layer::Here;
use crate::neighbours::{locate_at, seen};

/// Whether 4x4 block (`x`, `y`) of the grid lies in the macroblock whose first block is at
/// `first`, and if it does, whether it comes before that macroblock's block `before`, and so
/// is decoded when that one asks (6.4.11.4): `None` for a block outside the macroblock, which
/// is to be searched for. Most of the blocks beside a block are in its own macroblock, and
/// this answers for them from the block's place alone.
#[inline(always)]
pub(crate) fn within(first: (usize, usize), x: isize, y: isize, before: u8) -> Option<bool> {
    let (rx, ry) = (x - first.0 as isize, y - first.1 as isize);
    if !(0..4).contains(&rx) || !(0..4).contains(&ry) {
        return None;
    }
    let index = crate::tables::BLOCK_INDEX.get((ry * 4 + rx) as usize)?;
    Some(*index < before)
}

impl Current {
    /// Whether the macroblock left of the one at `at` (`above` the one above it), in raster
    /// order, is in the picture and was decoded in the same slice (6.4.9).
    #[inline(always)]
    fn beside(&self, at: Here, above: bool) -> bool {
        let n = if above {
            at.mb.checked_sub(self.mbs_x)
        } else if at.first.0 == 0 {
            None
        } else {
            at.mb.checked_sub(1)
        };
        n.and_then(|n| self.mbs.get(n))
            .is_some_and(|m| m.slice == at.slice)
    }

    /// The macroblock left of the one at `at` (`above` the one above it), if it is there:
    /// [`Current::neighbour`], from what the macroblock knows of its place.
    #[inline(always)]
    pub(crate) fn next_to<L: Layout>(&self, at: Here, above: bool) -> Option<&MbInfo> {
        let n = if L::PAIRS {
            self.neighbour::<L>(at.mb, above, at.slice)?
        } else if above {
            at.mb.checked_sub(self.mbs_x)?
        } else if at.first.0 == 0 {
            return None;
        } else {
            at.mb.checked_sub(1)?
        };
        self.mbs.get(n).filter(|m| m.slice == at.slice)
    }

    /// The luma 4x4 block left of the macroblock's row `row` of blocks, 0 to 3: the macroblock
    /// holding it and its place in the luma grid, column and row, if it is there.
    #[inline(always)]
    pub(crate) fn left_block<L: Layout>(&self, at: Here, row: usize) -> seen::Answer {
        if L::PAIRS {
            return self.left_in_pairs(at, row);
        }
        let (x, y) = at.first;
        self.beside(at, false)
            .then(|| (at.mb.wrapping_sub(1), x.wrapping_sub(1), y + row))
    }

    /// The luma 4x4 block above the macroblock's column `col` of blocks, 0 to 3, as
    /// [`Current::left_block`] gives the one to the left.
    #[inline(always)]
    pub(crate) fn above_block<L: Layout>(&self, at: Here, col: usize) -> seen::Answer {
        if L::PAIRS {
            return self.above_in_pairs(at, col);
        }
        let (x, y) = at.first;
        self.beside(at, true)
            .then(|| (at.mb.wrapping_sub(self.mbs_x), x + col, y.wrapping_sub(1)))
    }

    /// [`Current::left_block`]'s index in the luma grid.
    #[inline(always)]
    pub(crate) fn left_of<L: Layout>(&self, at: Here, row: usize) -> Option<usize> {
        self.left_block::<L>(at, row)
            .map(|(_, x, y)| y * self.w4() + x)
    }

    /// [`Current::above_block`]'s index in the luma grid.
    #[inline(always)]
    pub(crate) fn above<L: Layout>(&self, at: Here, col: usize) -> Option<usize> {
        self.above_block::<L>(at, col)
            .map(|(_, x, y)| y * self.w4() + x)
    }

    /// The chroma 4x4 block left of the macroblock's row `row` of chroma blocks, 0 or 1: its
    /// index in a chroma grid, if it is there.
    #[inline(always)]
    pub(crate) fn chroma_left_of<L: Layout>(&self, at: Here, row: usize) -> Option<usize> {
        if L::PAIRS {
            return self.chroma_left_in_pairs(at, row);
        }
        let (x, y) = (at.first.0 / 2, at.first.1 / 2);
        self.beside(at, false)
            .then(|| (y + row) * self.mbs_x * 2 + x.wrapping_sub(1))
    }

    /// The chroma 4x4 block above the macroblock's column `col` of chroma blocks, 0 or 1.
    #[inline(always)]
    pub(crate) fn chroma_above<L: Layout>(&self, at: Here, col: usize) -> Option<usize> {
        if L::PAIRS {
            return self.chroma_above_in_pairs(at, col);
        }
        let (x, y) = (at.first.0 / 2, at.first.1 / 2);
        self.beside(at, true)
            .then(|| y.wrapping_sub(1) * self.mbs_x * 2 + x + col)
    }

    /// What the macroblock at `at` of an MBAFF frame keeps of its lookups under: itself, its
    /// slice and its kind.
    #[inline(always)]
    fn seen_key(&self, at: Here) -> (usize, u32, bool) {
        (
            at.mb,
            at.slice,
            self.mbs.get(at.mb).is_some_and(|m| m.field),
        )
    }

    /// The luma block holding the location `to`, in luma samples from the macroblock's first
    /// (table 6-4), kept in `slot` as [`Current::block_at`] keeps it there: its macroblock and
    /// its place in the luma grid.
    #[inline(always)]
    fn luma_in_pairs(&self, at: Here, slot: usize, to: (isize, isize)) -> seen::Answer {
        self.seen
            .get(self.seen_key(at), slot, || self.find_luma(at, to))
    }

    /// Whether macroblock `n` is of the kind, frame or field, of the macroblock at `at`.
    #[inline(always)]
    fn alike(&self, at: Here, n: usize) -> bool {
        let field = |g: usize| self.mbs.get(g).is_some_and(|m| m.field);
        field(n) == field(at.mb)
    }

    /// [`Current::left_block`] in an MBAFF frame. The first row's is found by table 6-4 and
    /// kept. Every line left of a macroblock lies in the pair left of it, so the others are
    /// there if it is; and beside a pair of the macroblock's own kind they are one
    /// macroblock's rows in step with its own, so they follow from the first with no search.
    /// Beside a pair of the other kind each row is found by itself.
    #[inline(always)]
    fn left_in_pairs(&self, at: Here, row: usize) -> seen::Answer {
        if self.plain(at.mb, at.slice).is_some() {
            let n = self.plain_side(at.mb, Side::Left, at.slice);
            let found = n.map(|n| (n, at.first.0.wrapping_sub(1), at.first.1 + row));
            debug_assert_eq!(found, self.left_searched(at, row), "left of row {row}");
            return found;
        }
        self.left_searched(at, row)
    }

    /// [`Current::left_in_pairs`] beside pairs of either kind.
    #[inline(always)]
    fn left_searched(&self, at: Here, row: usize) -> seen::Answer {
        let first = || self.luma_in_pairs(at, seen::LEFT, (-1, 0));
        if row == 0 {
            return first();
        }
        self.seen.get(self.seen_key(at), seen::LEFT + 2 * row, || {
            let to = (-1, 4 * row as isize);
            let found = match first() {
                None => None,
                Some((n, x, y)) if self.alike(at, n) => Some((n, x, y + row)),
                Some(_) => self.find_luma(at, to),
            };
            debug_assert_eq!(found, self.find_luma(at, to), "left of row {row}");
            found
        })
    }

    /// [`Current::above_block`] in an MBAFF frame. The first column's is found by table 6-4
    /// and kept; the blocks above a macroblock are one macroblock's last row, whatever the
    /// kinds of the pairs, so the other columns follow from the first.
    #[inline(always)]
    fn above_in_pairs(&self, at: Here, col: usize) -> seen::Answer {
        if let Some(up) = self.plain(at.mb, at.slice) {
            let n = self.plain_side(at.mb, Side::Above, at.slice);
            debug_assert!(n.is_none_or(|n| self.last_row(n) == self.row_above(at.first.1, up)));
            let found = n.map(|n| (n, at.first.0 + col, self.row_above(at.first.1, up)));
            debug_assert_eq!(found, self.above_searched(at, col), "above column {col}");
            return found;
        }
        self.above_searched(at, col)
    }

    /// [`Current::above_in_pairs`] under a pair of either kind.
    #[inline(always)]
    fn above_searched(&self, at: Here, col: usize) -> seen::Answer {
        let first = || self.luma_in_pairs(at, seen::ABOVE, (0, -1));
        if col == 0 {
            return first();
        }
        self.seen.get(self.seen_key(at), seen::ABOVE + col, || {
            let found = first().map(|(n, x, y)| (n, x + col, y));
            let to = (4 * col as isize, -1);
            debug_assert_eq!(found, self.find_luma(at, to), "above column {col}");
            found
        })
    }

    /// [`Current::chroma_left_of`] in an MBAFF frame, from the luma block left of the first
    /// row as [`Current::left_in_pairs`] takes the other rows from it: a chroma block lies in
    /// the macroblock its luma blocks lie in, at half their column and row.
    #[inline(always)]
    fn chroma_left_in_pairs(&self, at: Here, row: usize) -> Option<usize> {
        if self.plain(at.mb, at.slice).is_some() {
            let n = self.plain_side(at.mb, Side::Left, at.slice);
            let (x, y) = (at.first.0.wrapping_sub(1), at.first.1);
            let found = n.map(|_| (y / 2 + row) * self.mbs_x * 2 + x / 2);
            debug_assert_eq!(
                found,
                self.chroma_left_searched(at, row),
                "chroma row {row}"
            );
            return found;
        }
        self.chroma_left_searched(at, row)
    }

    /// [`Current::chroma_left_in_pairs`] beside pairs of either kind.
    #[inline(always)]
    fn chroma_left_searched(&self, at: Here, row: usize) -> Option<usize> {
        let found = self
            .seen
            .get(self.seen_key(at), seen::CHROMA_LEFT + row, || {
                let to = (-1, 4 * row as isize);
                let w2 = self.mbs_x * 2;
                let found = match self.luma_in_pairs(at, seen::LEFT, (-1, 0)) {
                    None => None,
                    Some((n, x, y)) if self.alike(at, n) => {
                        Some((n, (y / 2 + row) * w2 + x / 2, 0))
                    }
                    Some(_) => self.find_chroma(at, to),
                };
                debug_assert_eq!(found, self.find_chroma(at, to), "chroma left of row {row}");
                found
            });
        found.map(|(_, i, _)| i)
    }

    /// [`Current::chroma_above`] in an MBAFF frame, from the luma block above the first
    /// column.
    #[inline(always)]
    fn chroma_above_in_pairs(&self, at: Here, col: usize) -> Option<usize> {
        if let Some(up) = self.plain(at.mb, at.slice) {
            let n = self.plain_side(at.mb, Side::Above, at.slice);
            let row = self.row_above(at.first.1, up) / 2;
            let found = n.map(|_| row * self.mbs_x * 2 + at.first.0 / 2 + col);
            debug_assert_eq!(found, self.chroma_above_searched(at, col), "chroma {col}");
            return found;
        }
        self.chroma_above_searched(at, col)
    }

    /// [`Current::chroma_above_in_pairs`] under a pair of either kind.
    #[inline(always)]
    fn chroma_above_searched(&self, at: Here, col: usize) -> Option<usize> {
        let found = self
            .seen
            .get(self.seen_key(at), seen::CHROMA_ABOVE + col, || {
                let w2 = self.mbs_x * 2;
                let above = self.luma_in_pairs(at, seen::ABOVE, (0, -1));
                let found = above.map(|(n, x, y)| (n, (y / 2) * w2 + x / 2 + col, 0));
                let to = (4 * col as isize, -1);
                debug_assert_eq!(found, self.find_chroma(at, to), "chroma above column {col}");
                found
            });
        found.map(|(_, i, _)| i)
    }

    /// Finds the luma block of [`Current::luma_in_pairs`]: its macroblock and its place in the
    /// luma grid, column and row.
    #[inline(never)]
    fn find_luma(&self, at: Here, to: (isize, isize)) -> seen::Answer {
        let g = (at.mb, at.first.0 / 4, at.first.1 / 4);
        let (n, xw, yw) = locate_at(self, g, to, (16, 16), at.slice)?;
        let w = self.mbs_x.max(1);
        Some((n, n % w * 4 + xw as usize / 4, n / w * 4 + yw as usize / 4))
    }

    /// Finds the chroma block of [`Current::chroma_left_in_pairs`] and
    /// [`Current::chroma_above_in_pairs`]: its macroblock and its index in a chroma grid.
    #[inline(never)]
    fn find_chroma(&self, at: Here, to: (isize, isize)) -> seen::Answer {
        let w = self.mbs_x.max(1);
        let g = (at.mb, at.first.0 / 4, at.first.1 / 4);
        let (n, xw, yw) = locate_at(self, g, to, (8, 8), at.slice)?;
        let (bx, by) = (n % w * 2 + xw as usize / 4, n / w * 2 + yw as usize / 4);
        Some((n, by * w * 2 + bx, 0))
    }
}

#[cfg(test)]
mod tests;
