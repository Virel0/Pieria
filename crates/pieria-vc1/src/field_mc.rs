//! Motion compensation in interlaced field pictures (clauses 10.3.2, 10.3.5.4.1 and
//! 10.3.5.4.4.2): a block predicted from the lines of one field of a reference frame, the
//! field of the other parity lying half a field line off, and the colour difference vector of
//! a macroblock's luma vectors.

use pieria_headers::vc1::MvMode;

use crate::frame::{Frame, Lines};
use crate::mc::{self, MAX, Reference};
use crate::mv::{chroma_mv, median3, median4};
use crate::pic::Pic;
use crate::predict::Prediction;
use crate::state::Mv;

impl Pic<'_> {
    /// The frame and the lines a vector into the same field or the `opposite` one predicts
    /// from, forward or `back`ward, with whether the lines are a first field of the frame
    /// being decoded.
    fn field_reference(&self, back: bool, opposite: bool) -> Option<(&Frame, Lines, bool)> {
        let field = self.field.as_ref()?;
        let lines = Lines::field(field.h.bottom != opposite);
        if back {
            return self.bwd.map(|f| (f, lines, false));
        }
        // A second field's opposite field is its own frame's first (clause 10.3.3); where the
        // stream gives a field no anchor before, that first field stands in for it.
        let first = Lines::field(!field.h.bottom);
        match (field.h.second && opposite, self.fwd, field.first) {
            (true, _, Some(own)) => Some((own, first, true)),
            (_, Some(anchor), _) => Some((anchor, lines, false)),
            (_, None, Some(own)) if field.h.second => Some((own, first, true)),
            _ => None,
        }
    }

    /// Predicts the `size` samples at (`x`, `y`) of plane `plane` of the field, displaced by
    /// `mv` in quarter samples of the plane, into `out` at `place`.
    #[allow(clippy::too_many_arguments)]
    fn predict_field_region(
        &self,
        plane: usize,
        (x, y): (usize, usize),
        mv: (i32, i32),
        (back, opposite): (bool, bool),
        size: (usize, usize),
        out: &mut [u8; MAX * MAX],
        place: (usize, usize),
    ) {
        let Some((frame, lines, own)) = self.field_reference(back, opposite) else {
            return;
        };
        // Figure 112: a field of the other parity lies half a line below a top field's lines
        // and above a bottom field's.
        let shift = match (lines.first == self.lines.first, self.bottom()) {
            (true, _) => 0,
            (false, true) => 2,
            (false, false) => -2,
        };
        let coded = (self.c.size.0 as usize, self.c.size.1 as usize);
        let r = Reference::new(frame, plane, coded, lines, own || frame.interlaced);
        let at = (x as i32 * 4 + mv.0, y as i32 * 4 + mv.1 + shift);
        let whole = size == (MAX, MAX) || (plane != 0 && place == (0, 0));
        let mut part = [0u8; MAX * MAX];
        let target = if whole { &mut *out } else { &mut part };
        if plane == 0 && self.mv_mode() != MvMode::HalfPelBilinear {
            mc::luma(&r, at, size, true, self.rnd, target);
        } else {
            mc::bilinear(&r, at, size, self.rnd, target);
        }
        if whole {
            return;
        }
        for (j, row) in part.chunks(MAX).take(size.1).enumerate() {
            let start = (place.1 + j) * MAX + place.0;
            if let (Some(dst), Some(src)) = (out.get_mut(start..start + size.0), row.get(..size.0))
            {
                dst.copy_from_slice(src);
            }
        }
    }

    /// `mv` in quarter samples, whatever the picture's units.
    #[inline]
    pub(crate) fn quarter(&self, mv: Mv) -> (i32, i32) {
        let scale = if self.halfpel() { 2 } else { 1 };
        (i32::from(mv.x) * scale, i32::from(mv.y) * scale)
    }

    /// The colour difference vector of a field macroblock's luma vectors and the field it
    /// refers to (figures 122 and 123): of one vector, or of four, of which those into the
    /// field most refer to count.
    pub(crate) fn field_chroma_mv(&self, mvs: &[Mv; 4], four: bool) -> ((i32, i32), bool) {
        let [first, ..] = *mvs;
        let (luma, opposite) = if four {
            let opposite = mvs.iter().filter(|m| m.opposite).count() > 2;
            let mut chosen = [(0i32, 0i32); 4];
            let mut count = 0;
            for m in mvs.iter().filter(|m| m.opposite == opposite) {
                if let Some(slot) = chosen.get_mut(count) {
                    *slot = self.quarter(*m);
                }
                count += 1;
            }
            let [a, b, c, d] = chosen;
            let luma = match count {
                4 => (median4([a.0, b.0, c.0, d.0]), median4([a.1, b.1, c.1, d.1])),
                3 => (median3(a.0, b.0, c.0), median3(a.1, b.1, c.1)),
                _ => ((a.0 + b.0) / 2, (a.1 + b.1) / 2),
            };
            (luma, opposite)
        } else {
            (self.quarter(first), first.opposite)
        };
        (chroma_mv(luma.0, luma.1, self.c.fast_uv_mc), opposite)
    }

    /// Predicts the field macroblock at `at` from its forward or `back`ward vectors `mvs`,
    /// one for the macroblock or `four`, one for each luma block. Returns the colour
    /// difference vector used and its field.
    pub(crate) fn predict_field_mb(
        &self,
        at: (usize, usize),
        mvs: &[Mv; 4],
        four: bool,
        back: bool,
        out: &mut Prediction,
    ) -> ((i32, i32), bool) {
        let (px, py) = (at.0 * 16, at.1 * 16);
        if four {
            for (blk, m) in mvs.iter().enumerate() {
                let (ox, oy) = ((blk & 1) * 8, (blk >> 1) * 8);
                let v = self.quarter(*m);
                let to = (back, m.opposite);
                self.predict_field_region(
                    0,
                    (px + ox, py + oy),
                    v,
                    to,
                    (8, 8),
                    &mut out.y,
                    (ox, oy),
                );
            }
        } else {
            let [m, ..] = *mvs;
            let to = (back, m.opposite);
            self.predict_field_region(
                0,
                (px, py),
                self.quarter(m),
                to,
                (16, 16),
                &mut out.y,
                (0, 0),
            );
        }
        let (c, opposite) = self.field_chroma_mv(mvs, four);
        for (plane, out) in out.c.iter_mut().enumerate() {
            let place = (at.0 * 8, at.1 * 8);
            self.predict_field_region(plane + 1, place, c, (back, opposite), (8, 8), out, (0, 0));
        }
        (c, opposite)
    }
}
