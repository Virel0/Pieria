//! Motion compensation in interlaced frame pictures (clauses 10.7.3.7 and 10.7.4.1): a
//! macroblock predicted whole or a block at a time from the frame's lines, or a field at a
//! time from the lines of one field of the reference.

use crate::frame::{Frame, Lines};
use crate::mc::{self, MAX, Reference};
use crate::pic::Pic;
use crate::predict::Prediction;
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

/// Copies the `w` by `h` block `part` into `out` at (`x`, `y`), its lines `step` apart.
#[inline]
fn paste(
    out: &mut [u8; MAX * MAX],
    part: &[u8; MAX * MAX],
    (x, y): (usize, usize),
    (w, h): (usize, usize),
    step: usize,
) {
    for (j, row) in part.chunks(MAX).take(h).enumerate() {
        let start = (y + j * step) * MAX + x;
        if let (Some(dst), Some(src)) = (out.get_mut(start..start + w), row.get(..w)) {
            dst.copy_from_slice(src);
        }
    }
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

    /// Predicts one region of a plane from `frame`: `size` samples at (`x`, `y`) of the plane
    /// displaced by `mv` (in quarter samples of the plane), pasted into `out` at `place`. A
    /// field region (`field` its parity) takes every other line from one field of the
    /// reference, whichever the vector's whole part points at (clause 10.7.4.1).
    #[allow(clippy::too_many_arguments)]
    fn predict_region(
        &self,
        frame: &Frame,
        plane: usize,
        (x, y): (usize, usize),
        mv: (i32, i32),
        size: (usize, usize),
        field: Option<usize>,
        out: &mut [u8; MAX * MAX],
        place: (usize, usize),
    ) {
        let coded = (self.c.size.0 as usize, self.c.size.1 as usize);
        let mut part = [0u8; MAX * MAX];
        let xr = x as i32 * 4 + mv.0;
        let (lines, yq, step, top) = match field {
            None => (Lines::FRAME, y as i32 * 4 + mv.1, 1, place.1),
            Some(parity) => {
                let yr = (y + parity) as i32 * 4 + mv.1;
                let line = yr >> 2;
                let lines = Lines::field(line & 1 == 1);
                (lines, (line >> 1) * 4 + (yr & 3), 2, place.1 + parity)
            }
        };
        let r = Reference::new(frame, plane, coded, lines, frame.interlaced);
        if plane == 0 {
            mc::luma(&r, (xr, yq), size, true, self.rnd, &mut part);
        } else {
            mc::bilinear(&r, (xr, yq), size, self.rnd, &mut part);
        }
        paste(out, &part, (place.0, top), size, step);
    }

    /// Predicts the macroblock at `at`, whose vectors (forward or `back`ward) are of
    /// `mv_type`, from `frame`.
    pub(crate) fn predict_frame_mb(
        &self,
        frame: &Frame,
        at: (usize, usize),
        mv_type: MvType,
        back: bool,
        out: &mut Prediction,
    ) {
        let mvs = self.mb_mvs(at, back);
        match mv_type {
            MvType::OneMv => self.predict_frame_whole(frame, at, mvs[0], out),
            MvType::TwoField => {
                self.predict_frame_field(frame, at, false, mvs[0], out);
                self.predict_frame_field(frame, at, true, mvs[2], out);
            }
            MvType::FourFrame | MvType::FourField => {
                let field = mv_type == MvType::FourField;
                for (b, mv) in mvs.into_iter().enumerate() {
                    self.predict_frame_block(frame, at, b, mv, field, out);
                }
            }
        }
    }

    /// Predicts a whole macroblock with one frame vector.
    pub(crate) fn predict_frame_whole(
        &self,
        frame: &Frame,
        at: (usize, usize),
        mv: Mv,
        out: &mut Prediction,
    ) {
        let v = (i32::from(mv.x), i32::from(mv.y));
        let luma = (at.0 * 16, at.1 * 16);
        self.predict_region(frame, 0, luma, v, (16, 16), None, &mut out.y, (0, 0));
        let c = frame_chroma_mv(mv, false);
        for (plane, out) in out.c.iter_mut().enumerate() {
            let chroma = (at.0 * 8, at.1 * 8);
            self.predict_region(frame, plane + 1, chroma, c, (8, 8), None, out, (0, 0));
        }
    }

    /// Predicts one field (the `bottom` one or the top) of a macroblock with a field vector.
    pub(crate) fn predict_frame_field(
        &self,
        frame: &Frame,
        at: (usize, usize),
        bottom: bool,
        mv: Mv,
        out: &mut Prediction,
    ) {
        let parity = Some(usize::from(bottom));
        let v = (i32::from(mv.x), i32::from(mv.y));
        let luma = (at.0 * 16, at.1 * 16);
        self.predict_region(frame, 0, luma, v, (16, 8), parity, &mut out.y, (0, 0));
        let c = frame_chroma_mv(mv, true);
        for (plane, out) in out.c.iter_mut().enumerate() {
            let chroma = (at.0 * 8, at.1 * 8);
            self.predict_region(frame, plane + 1, chroma, c, (8, 4), parity, out, (0, 0));
        }
    }

    /// Predicts block `b` of a 4 Frame MV macroblock, or field block `b` of a 4 Field MV one,
    /// with its part of the colour difference blocks.
    fn predict_frame_block(
        &self,
        frame: &Frame,
        at: (usize, usize),
        b: usize,
        mv: Mv,
        field: bool,
        out: &mut Prediction,
    ) {
        let v = (i32::from(mv.x), i32::from(mv.y));
        let c = frame_chroma_mv(mv, field);
        let (right, low) = (b & 1, b >> 1);
        // A field block is the left or right half of one field's lines.
        let (parity, dy) = if field { (Some(low), 0) } else { (None, low) };
        let luma = (at.0 * 16 + right * 8, at.1 * 16 + dy * 8);
        let place = (right * 8, dy * 8);
        self.predict_region(frame, 0, luma, v, (8, 8), parity, &mut out.y, place);
        for (plane, out) in out.c.iter_mut().enumerate() {
            let chroma = (at.0 * 8 + right * 4, at.1 * 8 + dy * 4);
            let place = (right * 4, dy * 4);
            self.predict_region(frame, plane + 1, chroma, c, (4, 4), parity, out, place);
        }
    }
}
