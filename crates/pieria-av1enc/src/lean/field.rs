//! How a coded frame's blocks moved, kept for the frames coded after it to start from: a
//! block moves between two frames about as it moved between two others near them, by as
//! much less or more as the frames lie nearer or farther apart.

use crate::frame::{Grid, Mv, Refs};

/// How one 8 × 8 block moved: its vector and how many pictures before the frame the frame
/// it points into is shown, negative for one shown after; 0 for a block with no vector.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Moved {
    mv: [i16; 2],
    span: i8,
}

/// The vectors of a frame's 8 × 8 blocks.
#[derive(Debug, Clone, Default)]
pub(crate) struct Field {
    across: usize,
    moved: Vec<Moved>,
}

impl Field {
    /// Empties the field, for a frame of `mi_cols` × `mi_rows` 4 × 4 blocks.
    pub(crate) fn clear(&mut self, mi_cols: usize, mi_rows: usize) {
        self.across = mi_cols.div_ceil(2);
        self.moved.clear();
        self.moved
            .resize(self.across * mi_rows.div_ceil(2), Moved::default());
    }

    /// Takes the vectors of the blocks `grid` holds, of a frame whose references are shown
    /// `spans.0` pictures before it and `spans.1` after.
    pub(crate) fn take(
        &mut self,
        grid: &Grid,
        rows: (usize, usize),
        cols: (usize, usize),
        spans: (u8, u8),
    ) {
        for r in (rows.0..rows.1).step_by(2) {
            for c in (cols.0..cols.1).step_by(2) {
                let entry = grid.entry(r, c);
                if !entry.inter {
                    continue;
                }
                let span = match grid.second(r, c).refs {
                    Refs::Back => -(spans.1 as i8),
                    Refs::Last | Refs::Both => spans.0 as i8,
                };
                let mv = [entry.mv[0] as i16, entry.mv[1] as i16];
                if let Some(slot) = self.moved.get_mut(r / 2 * self.across + c / 2) {
                    *slot = Moved { mv, span };
                }
            }
        }
    }

    /// The vectors the block at luma sample `x`, `y` would have into a frame shown `past`
    /// pictures before the one in hand and into one shown `future` pictures after it, if the
    /// block there in this field's frame has one: quarter samples.
    pub(crate) fn towards(
        &self,
        (x, y): (usize, usize),
        (past, future): (u8, u8),
    ) -> Option<[Mv; 2]> {
        let moved = self.moved.get(y / 8 * self.across + x / 8)?;
        if moved.span == 0 || x / 8 >= self.across {
            return None;
        }
        let span = i32::from(moved.span);
        let scaled = |by: i32| moved.mv.map(|v| (i32::from(v) * by / span) & !1);
        Some([scaled(i32::from(past)), scaled(-i32::from(future))])
    }
}
