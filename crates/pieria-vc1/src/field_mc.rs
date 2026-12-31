//! Motion compensation in interlaced field pictures (clauses 10.3.2, 10.3.5.4.1 and
//! 10.3.5.4.4.2): a block predicted from the lines of one field of a reference frame, the
//! field of the other parity lying half a field line off, and the colour difference vector of
//! a macroblock's luma vectors.

use pieria_headers::vc1::MvMode;

use crate::frame::{Frame, Lines};
use crate::mc::{self, Reference};
use crate::mv::{chroma_mv, median3, median4};
use crate::pic::Pic;
use crate::predict::{Motion, Planes};
use crate::state::Mv;

/// What prediction needs of an interlaced field picture.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FieldMotion<'a> {
    picture: Motion<'a>,
    fwd: Option<&'a Frame>,
    bwd: Option<&'a Frame>,
    /// A second field's frame as its first field left it.
    first: Option<&'a Frame>,
    /// Whether the field is the bottom one, and whether it is its frame's second.
    bottom: bool,
    second: bool,
    /// Whether vectors are in half samples, and luma is interpolated bilinearly.
    halfpel: bool,
    bilinear: bool,
}

impl<'a> Pic<'a> {
    /// What prediction needs of the field picture.
    pub(crate) fn field_motion(&self) -> FieldMotion<'a> {
        let field = self.field.as_ref();
        FieldMotion {
            picture: self.motion(),
            fwd: self.fwd,
            bwd: self.bwd,
            first: field.and_then(|f| f.first),
            bottom: self.bottom(),
            second: field.is_some_and(|f| f.h.second),
            halfpel: self.halfpel(),
            bilinear: self.mv_mode() == MvMode::HalfPelBilinear,
        }
    }
}

/// Where a field macroblock's vector points: forward or `back`ward, into the field of the same
/// parity or the `opposite` one.
#[derive(Debug, Clone, Copy)]
struct Into {
    back: bool,
    opposite: bool,
}

impl<'a> FieldMotion<'a> {
    /// The frame and the lines a vector `into` a field predicts from, with whether the lines
    /// are a first field of the frame being decoded.
    fn reference(&self, into: Into) -> Option<(&'a Frame, Lines, bool)> {
        let lines = Lines::field(self.bottom != into.opposite);
        if into.back {
            return self.bwd.map(|f| (f, lines, false));
        }
        // A second field's opposite field is its own frame's first (clause 10.3.3); where the
        // stream gives a field no anchor before, that first field stands in for it.
        let first = Lines::field(!self.bottom);
        match (self.second && into.opposite, self.fwd, self.first) {
            (true, _, Some(own)) => Some((own, first, true)),
            (_, Some(anchor), _) => Some((anchor, lines, false)),
            (_, None, Some(own)) if self.second => Some((own, first, true)),
            _ => None,
        }
    }

    /// Predicts the luma block of `size` at `place` of the macroblock at `at`, or without a
    /// size both its colour difference blocks, displaced by `mv` in quarter samples of the
    /// plane.
    fn predict(
        &self,
        at: (usize, usize),
        mv: (i32, i32),
        into: Into,
        luma: Option<((usize, usize), (usize, usize))>,
        out: &mut Planes<'_>,
    ) {
        let Some((frame, lines, own)) = self.reference(into) else {
            return;
        };
        // Figure 112: a field of the other parity lies half a line below a top field's lines
        // and above a bottom field's.
        let shift = match (lines == Lines::field(self.bottom), self.bottom) {
            (true, _) => 0,
            (false, true) => 2,
            (false, false) => -2,
        };
        let Motion { c, rnd, .. } = self.picture;
        let coded = (c.size.0 as usize, c.size.1 as usize);
        let r = |plane| Reference::new(frame, plane, coded, lines, own || frame.interlaced);
        let from = |x: usize, y: usize| (x as i32 * 4 + mv.0, y as i32 * 4 + mv.1 + shift);
        let Some((place, size)) = luma else {
            let from = from(at.0 * 8, at.1 * 8);
            mc::chroma([r(1), r(2)], from, (8, 8), rnd, out.chroma((0, 0), 1));
            return;
        };
        let from = from(at.0 * 16 + place.0, at.1 * 16 + place.1);
        let to = out.at(0, place, 1);
        if self.bilinear {
            mc::bilinear(&r(0), from, size, rnd, to);
        } else {
            mc::luma(&r(0), from, size, true, rnd, to);
        }
    }

    /// `mv` in quarter samples, whatever the picture's units.
    #[inline]
    fn quarter(&self, mv: Mv) -> (i32, i32) {
        let scale = if self.halfpel { 2 } else { 1 };
        (i32::from(mv.x) * scale, i32::from(mv.y) * scale)
    }

    /// The colour difference vector of a field macroblock's luma vectors and the field it
    /// refers to (figures 122 and 123): of one vector, or of four, of which those into the
    /// field most refer to count.
    fn chroma_mv(&self, mvs: &[Mv; 4], four: bool) -> ((i32, i32), bool) {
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
        (
            chroma_mv(luma.0, luma.1, self.picture.c.fast_uv_mc),
            opposite,
        )
    }

    /// Predicts the field macroblock at `at` from its forward or `back`ward vectors `mvs`,
    /// one for the macroblock or `four`, one for each luma block. Returns the colour
    /// difference vector used and its field.
    pub(crate) fn macroblock(
        &self,
        at: (usize, usize),
        mvs: &[Mv; 4],
        four: bool,
        back: bool,
        out: &mut Planes<'_>,
    ) -> ((i32, i32), bool) {
        let [first, ..] = mvs;
        let into = |opposite| Into { back, opposite };
        if four {
            for (blk, m) in mvs.iter().enumerate() {
                let block = Some((((blk & 1) * 8, (blk >> 1) * 8), (8, 8)));
                self.predict(at, self.quarter(*m), into(m.opposite), block, out);
            }
        } else {
            let whole = Some(((0, 0), (16, 16)));
            self.predict(at, self.quarter(*first), into(first.opposite), whole, out);
        }
        let (c, opposite) = self.chroma_mv(mvs, four);
        if !self.picture.luma_only {
            self.predict(at, c, into(opposite), None, out);
        }
        (c, opposite)
    }
}
