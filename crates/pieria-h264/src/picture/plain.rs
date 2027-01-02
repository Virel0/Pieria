//! The neighbours of a macroblock of an MBAFF frame whose pair lies among pairs of its own
//! kind, frame pairs or field pairs: most macroblocks of most interlaced streams. Table 6-4
//! then has one case a neighbour, and the macroblock across is at a fixed step in the grid, so
//! nothing is searched for and nothing kept ([`crate::neighbours::Seen`] serves the rest).
//!
//! The grid holds a pair's top macroblock in the row above its bottom one. Among frame pairs
//! that is the order of the picture's lines, and the neighbours are those of a frame: the
//! macroblock to the left, the one above, and those above to either side, but that a pair's
//! bottom macroblock has none above to its right (its pair's top one is above it, and the pair
//! to the right isn't decoded yet). Among field pairs a macroblock's neighbours are of its own
//! field: the macroblock to the left in its own row of the grid, and above it the macroblock of
//! its parity in the pair above, two rows up in the grid, whose last row of blocks is the one
//! above its first.

use super::Current;

/// A macroblock beside another: to its left, above it, above to its right, above to its left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
    Left,
    Above,
    AboveRight,
    AboveLeft,
}

/// Every [`Side`], in the order they are kept in.
const SIDES: [Side; 4] = [Side::Left, Side::Above, Side::AboveRight, Side::AboveLeft];

impl Current {
    /// Whether macroblock `mb`'s pair lies among pairs of its own kind, and if so how many
    /// rows of the grid up the macroblock above it is: 1 among frame pairs, 2 among field
    /// pairs. The pairs to its left, above it and above to either side count, where the
    /// picture has them; one no slice has decoded yet counts as a frame pair, and is found
    /// not to be there when asked for. A macroblock asks for its sides for every context and
    /// prediction, so this and the macroblocks on its four sides as slice `slice` sees them
    /// ([`Current::plain_side`]) are found at the first asking and kept for the macroblock
    /// asked about last.
    #[inline(always)]
    pub(crate) fn plain(&self, mb: usize, slice: u32) -> Option<usize> {
        let kept = &self.seen.plain;
        if kept.key.get() != (mb, slice) {
            self.keep_plain(mb, slice);
        }
        let up = kept.up.get();
        (up != 0).then_some(usize::from(up))
    }

    /// Finds and keeps what [`Current::plain`] gives for macroblock `mb` in slice `slice`.
    #[inline(never)]
    fn keep_plain(&self, mb: usize, slice: u32) {
        let kept = &self.seen.plain;
        let up = self.find_plain(mb);
        kept.key.set((mb, slice));
        kept.up.set(up.unwrap_or(0) as u8);
        if let Some(up) = up {
            for (side, cell) in SIDES.into_iter().zip(&kept.sides) {
                cell.set(self.find_side(mb, up, side, slice).unwrap_or(usize::MAX));
            }
        }
    }

    /// [`Current::plain`], worked out.
    fn find_plain(&self, mb: usize) -> Option<usize> {
        let w = self.mbs_x.max(1);
        let (column, row) = self.column_row(mb);
        let field = self.mbs.get(mb)?.field;
        let top = (row & !1) * w + column;
        // The top macroblock of the pair `dx` pairs across and one pair row up (`up`) or in
        // this pair's row: of this pair's kind, or outside the picture.
        let alike = |dx: isize, up: bool| {
            let Some(x) = column.checked_add_signed(dx).filter(|&x| x < w) else {
                return true;
            };
            let Some(t) = (top - column + x).checked_sub(if up { 2 * w } else { 0 }) else {
                return true;
            };
            self.mbs.get(t).is_none_or(|m| m.field == field)
        };
        (alike(-1, false) && alike(0, true) && alike(-1, true) && alike(1, true))
            .then_some(if field { 2 } else { 1 })
    }

    /// The macroblock on side `side` of macroblock `mb`, whose pair lies among pairs of its
    /// own kind ([`Current::plain`], asked just before for `mb` and `slice`): if it is in the
    /// picture and its pair was decoded in slice `slice` (6.4.12.2, table 6-4).
    #[inline(always)]
    pub(crate) fn plain_side(&self, mb: usize, side: Side, slice: u32) -> Option<usize> {
        let kept = &self.seen.plain;
        debug_assert_eq!(kept.key.get(), (mb, slice), "asked about after `plain`");
        let [left, above, above_right, above_left] = &kept.sides;
        let n = match side {
            Side::Left => left,
            Side::Above => above,
            Side::AboveRight => above_right,
            Side::AboveLeft => above_left,
        }
        .get();
        (n != usize::MAX).then_some(n)
    }

    /// [`Current::plain_side`], worked out.
    fn find_side(&self, mb: usize, up: usize, side: Side, slice: u32) -> Option<usize> {
        let w = self.mbs_x.max(1);
        let (column, row) = self.column_row(mb);
        // A frame pair's bottom macroblock: its own pair's top one is above it, whatever its
        // slice; above to its left is the top one of the pair to the left; and above to its
        // right there is none.
        let under = up == 1 && row % 2 == 1;
        let n = match side {
            Side::Left => mb.checked_sub(1).filter(|_| column > 0)?,
            Side::Above if under => return Some(mb - w),
            Side::Above => mb.checked_sub(up * w)?,
            Side::AboveRight if under || column + 1 >= w => return None,
            Side::AboveRight => mb.checked_sub(up * w)? + 1,
            Side::AboveLeft if column == 0 => return None,
            Side::AboveLeft => mb.checked_sub(up * w)? - 1,
        };
        // A pair is there if its top macroblock was decoded in the slice: the macroblock
        // itself, or the one above it where it is in an odd row of the grid, which follows
        // from this macroblock's row and how far up the other is.
        let rows_up = if side == Side::Left { 0 } else { up };
        let odd = (row + rows_up) % 2;
        let top = n.checked_sub(odd * w)?;
        debug_assert_eq!(top, ((n / w) & !1) * w + n % w);
        (self.mbs.get(top)?.slice == slice).then_some(n)
    }

    /// The 4x4 block at (`x`, `y`) of the luma grid, (`rx`, `ry`) blocks from the first of
    /// macroblock `current` and outside it, as the blocks beside a macroblock are asked for
    /// (`Current::block_in_pairs`): the macroblock holding it and its place in the grid, if
    /// it is there. `None` where `current`'s pair doesn't lie among pairs of its own kind, or
    /// the block isn't just left of the macroblock, above it, or above to either side.
    #[inline]
    pub(crate) fn plain_block(
        &self,
        (x, y): (isize, isize),
        (rx, ry): (isize, isize),
        current: usize,
        slice: u32,
    ) -> Option<Option<(usize, usize, usize)>> {
        let side = match (rx, ry) {
            (-1, 0..4) => Side::Left,
            (-1, -1) => Side::AboveLeft,
            (0..4, -1) => Side::Above,
            (4, -1) => Side::AboveRight,
            _ => return None,
        };
        let up = self.plain(current, slice)?;
        let n = self.plain_side(current, side, slice);
        Some(n.map(|n| {
            let row = if side == Side::Left {
                y as usize
            } else {
                self.row_above(self.column_row(current).1 * 4, up)
            };
            debug_assert!(side == Side::Left || row == self.last_row(n));
            (n, x as usize, row)
        }))
    }

    /// The last row of 4x4 blocks of macroblock `n` in the luma grid: the row above the first
    /// of a macroblock it lies above.
    #[inline]
    pub(crate) fn last_row(&self, n: usize) -> usize {
        n / self.mbs_x.max(1) * 4 + 3
    }

    /// [`Current::last_row`] of the macroblock above one whose first row of blocks is `first`
    /// in the luma grid, or above it to either side, `up` rows of macroblocks up
    /// ([`Current::plain`]).
    #[inline(always)]
    pub(crate) fn row_above(&self, first: usize, up: usize) -> usize {
        (first + 3).wrapping_sub(4 * up)
    }
}
