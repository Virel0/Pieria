//! Motion compensation in interlaced frame pictures (clauses 10.7.3.7 and 10.7.4.1): a
//! macroblock predicted whole or a block at a time from the frame's lines, or a field at a
//! time from the lines of one field of the reference.

use crate::frame::{Frame, Lines};
use crate::mc::{self, Reference};
use crate::pic::Pic;
use crate::predict::{Motion, Planes};
use crate::state::{Mv, MvType};

/// Figure 148's `s_RndTblField`.
const FIELD_ROUND: [i32; 16] = [0, 0, 1, 2, 4, 4, 5, 6, 2, 2, 3, 8, 6, 6, 7, 12];

/// The colour difference vector of a luma vector (figure 148).
#[inline]
pub(crate) fn frame_chroma_mv(mv: Mv, field: bool) -> (i32, i32) {
    let (x, y) = (i32::from(mv.x), i32::from(mv.y));
    let cx = (x + i32::from(x & 3 == 3)) >> 1;
    let cy = if field {
        (y >> 4) * 8 + FIELD_ROUND.get((y & 15) as usize).copied().unwrap_or(0)
    } else {
        (y + i32::from(y & 3 == 3)) >> 1
    };
    (cx, cy)
}

impl Pic<'_> {
    /// The four vectors of the macroblock at `at`, forward or `back`ward.
    pub(crate) fn mb_mvs(&self, at: (usize, usize), back: bool) -> [Mv; 4] {
        let grid = if back { &self.st.mv_back } else { &self.st.mv };
        let w = self.mb_w * 2;
        let get = |b: usize| {
            let i = (at.1 * 2 + (b >> 1)) * w + at.0 * 2 + (b & 1);
            grid.get(i).copied().unwrap_or_default()
        };
        [get(0), get(1), get(2), get(3)]
    }
}

/// A region of a macroblock that one vector predicts, in luma samples: in colour difference
/// planes it is at half the place, with half the size.
#[derive(Debug, Clone, Copy)]
struct Region {
    /// Its place in the macroblock.
    place: (usize, usize),
    size: (usize, usize),
    /// Which field's lines it takes, every other one of the macroblock's; None for all.
    field: Option<usize>,
}

impl Motion<'_> {
    /// Predicts `region` of the macroblock at `at` from `frame` with the vector `mv`. A field
    /// region takes every other line from one field of the reference, whichever the vector's
    /// whole part points at (clause 10.7.4.1).
    fn region(
        &self,
        frame: &Frame,
        at: (usize, usize),
        region: Region,
        mv: Mv,
        out: &mut Planes<'_>,
    ) {
        let coded = (self.c.size.0 as usize, self.c.size.1 as usize);
        let Region { place, size, field } = region;
        // The place `mv` points at from (`x`, `y`) of a plane, and the lines it is on.
        let source = |(x, y): (usize, usize), mv: (i32, i32)| {
            let x = x as i32 * 4 + mv.0;
            let y = (y + field.unwrap_or(0)) as i32 * 4 + mv.1;
            if field.is_none() {
                return (Lines::FRAME, (x, y));
            }
            let line = y >> 2;
            let lines = Lines::field(line & 1 == 1);
            (lines, (x, (line >> 1) * 4 + (y & 3)))
        };
        let reference = |plane, lines| Reference::new(frame, plane, coded, lines, frame.interlaced);
        let (first, step) = (field.unwrap_or(0), if field.is_some() { 2 } else { 1 });
        let luma = (at.0 * 16 + place.0, at.1 * 16 + place.1);
        let (lines, from) = source(luma, (i32::from(mv.x), i32::from(mv.y)));
        let to = out.at(0, (place.0, place.1 + first), step);
        mc::luma(&reference(0, lines), from, size, true, self.rnd, to);
        if self.luma_only {
            return;
        }
        let place = (place.0 / 2, place.1 / 2);
        let chroma = (at.0 * 8 + place.0, at.1 * 8 + place.1);
        let (lines, from) = source(chroma, frame_chroma_mv(mv, field.is_some()));
        let to = out.chroma((place.0, place.1 + first), step);
        let both = [reference(1, lines), reference(2, lines)];
        mc::chroma(both, from, (size.0 / 2, size.1 / 2), self.rnd, to);
    }

    /// Predicts the macroblock at `at`, whose vectors `mvs` are of `mv_type`, from `frame`.
    pub(crate) fn frame_mb(
        &self,
        frame: &Frame,
        at: (usize, usize),
        mv_type: MvType,
        mvs: &[Mv; 4],
        out: &mut Planes<'_>,
    ) {
        match mv_type {
            MvType::OneMv => self.frame_whole(frame, at, mvs[0], out),
            MvType::TwoField => {
                self.frame_field(frame, at, false, mvs[0], out);
                self.frame_field(frame, at, true, mvs[2], out);
            }
            MvType::FourFrame | MvType::FourField => {
                for (b, &mv) in mvs.iter().enumerate() {
                    let (right, low) = ((b & 1) * 8, b >> 1);
                    // A field block is the left or right half of one field's lines.
                    let (field, y) = if mv_type == MvType::FourField {
                        (Some(low), 0)
                    } else {
                        (None, low * 8)
                    };
                    let region = Region {
                        place: (right, y),
                        size: (8, 8),
                        field,
                    };
                    self.region(frame, at, region, mv, out);
                }
            }
        }
    }

    /// Predicts a whole macroblock with one frame vector.
    pub(crate) fn frame_whole(
        &self,
        frame: &Frame,
        at: (usize, usize),
        mv: Mv,
        out: &mut Planes<'_>,
    ) {
        let region = Region {
            place: (0, 0),
            size: (16, 16),
            field: None,
        };
        self.region(frame, at, region, mv, out);
    }

    /// Predicts one field (the `bottom` one or the top) of a macroblock with a field vector.
    pub(crate) fn frame_field(
        &self,
        frame: &Frame,
        at: (usize, usize),
        bottom: bool,
        mv: Mv,
        out: &mut Planes<'_>,
    ) {
        let region = Region {
            place: (0, 0),
            size: (16, 8),
            field: Some(usize::from(bottom)),
        };
        self.region(frame, at, region, mv, out);
    }
}
