//! A whole macroblock's places in the picture's grids written at once: a skipped, direct or
//! intra macroblock has one motion, or none, and no coefficients, and its rows of the grids
//! are then whole arrays, where its blocks' entries were written one by one.

use super::{Current, Split};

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
        let w = self.mbs_x.max(1);
        let (x, y) = self.column_row(mb);
        let (w4, w8) = (w * 4, w * 2);
        for row in 0..4 {
            let at = (4 * y + row) * w4 + 4 * x;
            let vectors = self.motion.mv.get_mut(at..);
            if let Some(four) = vectors.and_then(<[_]>::first_chunk_mut::<4>) {
                *four = [mv; 4];
            }
            let differences = self.mvd.get_mut(at..);
            if let Some(four) = differences.and_then(<[_]>::first_chunk_mut::<4>) {
                *four = [mvd; 4];
            }
        }
        for row in 0..2 {
            let at = (2 * y + row) * w8 + 2 * x;
            let indices = self.motion.refs.get_mut(at..);
            if let Some(two) = indices.and_then(<[_]>::first_chunk_mut::<2>) {
                *two = [refs; 2];
            }
            let named = self.motion.pics.get_mut(at..);
            if let Some(two) = named.and_then(<[_]>::first_chunk_mut::<2>) {
                *two = [pics; 2];
            }
        }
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
        let w = self.mbs_x.max(1);
        let (x, y) = self.column_row(mb);
        let (w4, w2) = (w * 4, w * 2);
        for row in 0..4 {
            let at = (4 * y + row) * w4 + 4 * x;
            if let Some(four) = self
                .counts
                .get_mut(at..)
                .and_then(<[_]>::first_chunk_mut::<4>)
            {
                *four = [0; 4];
            }
            if let Some(four) = self
                .modes
                .get_mut(at..)
                .and_then(<[_]>::first_chunk_mut::<4>)
            {
                *four = [2; 4];
            }
        }
        for grid in &mut self.chroma_counts {
            for row in 0..2 {
                let at = (2 * y + row) * w2 + 2 * x;
                if let Some(two) = grid.get_mut(at..).and_then(<[_]>::first_chunk_mut::<2>) {
                    *two = [0; 2];
                }
            }
        }
    }
}
