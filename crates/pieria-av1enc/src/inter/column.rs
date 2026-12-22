//! The interpolation's first pass shared by vectors of one column ([`Column`]).

use super::{Reference, Room, SCALE_SUBPEL_BITS, first_pass, second_pass, start};

/// The first pass of a luma block's prediction, kept for vectors that differ in their row
/// component alone: they filter the same rows of the reference along the row, so the pass
/// is made once, over the rows any of them needs, and each takes its own from it.
pub(crate) struct Column {
    /// The first pass's rows, `n` wide.
    intermediate: Vec<i16>,
    /// The reference row the first of them was made from.
    top: i64,
    /// The block's first row and its side.
    y: usize,
    n: usize,
}

impl Column {
    /// The first pass for the `n` × `n` luma block at `x`, `y` moved by vectors whose column
    /// component is `mv_column` and whose row components run from `rows.0` to `rows.1`, in
    /// vectors of `room`, which [`Column::give_back`] returns.
    pub(crate) fn new(
        reference: &Reference<'_>,
        (x, y, n): (usize, usize, usize),
        mv_column: i32,
        rows: (i32, i32),
        room: &mut Room,
    ) -> Self {
        let sx = start(x, mv_column, 0);
        let (ix, fx) = (sx >> SCALE_SUBPEL_BITS, ((sx >> 6) & 15) as usize);
        let first = start(y, rows.0, 0) >> SCALE_SUBPEL_BITS;
        let last = start(y, rows.1, 0) >> SCALE_SUBPEL_BITS;
        let top = first.min(last) - 3;
        let count = (first.max(last) - top) as usize + n + 4;
        first_pass(reference, 0, (ix, fx), (top, count), (n, room));
        Self {
            intermediate: std::mem::replace(&mut room.rows, std::mem::take(&mut room.column)),
            top,
            y,
            n,
        }
    }

    /// The block's prediction moved by the row component `mv_row`, which must lie in the
    /// range the first pass was made for, into `out`: [`super::predict_in`]'s, sample for sample.
    pub(crate) fn predict(&self, mv_row: i32, bit_depth: u8, out: &mut [u16]) {
        let sy = start(self.y, mv_row, 0);
        let (iy, fy) = (sy >> SCALE_SUBPEL_BITS, ((sy >> 6) & 15) as usize);
        let from = if fy == 0 { iy } else { iy - 3 };
        let skip = usize::try_from(from - self.top).unwrap_or(0) * self.n;
        let rows = self.intermediate.get(skip..).unwrap_or(&[]);
        second_pass(rows, (self.n, self.n), fy, bit_depth, out);
    }

    /// Leaves the pass's vector in `room` for the next.
    pub(crate) fn give_back(self, room: &mut Room) {
        room.column = self.intermediate;
    }
}
