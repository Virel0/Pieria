//! Predicting a progressive macroblock's samples from a reference frame (clause 8.3.6.5),
//! into its place in the frame or beside it.

use pieria_headers::vc1::{Coding, Profile};

use crate::frame::{Frame, Lines};
use crate::mc::{self, MAX, Reference};
use crate::mv::chroma_mv;
use crate::pic::Pic;
use crate::simd::{self, Place, Source};
use crate::state::Mv;

/// A macroblock's prediction from one anchor, to average with that from the other: its luma, 16
/// samples a row, and its colour difference blocks.
#[derive(Debug, Clone)]
pub(crate) struct Prediction {
    pub(crate) y: [u8; MAX * MAX],
    pub(crate) c: [[u8; MAX * MAX]; 2],
}

impl Default for Prediction {
    fn default() -> Self {
        Self {
            y: [0; MAX * MAX],
            c: [[0; MAX * MAX]; 2],
        }
    }
}

impl Prediction {
    /// The macroblock's planes, to predict into.
    pub(crate) fn planes(&mut self) -> Planes<'_> {
        let [cb, cr] = &mut self.c;
        Planes([(&mut self.y).into(), cb.into(), cr.into()])
    }

    /// Averages every `step`th line from line `first` on into the macroblock at `to`, with
    /// `luma_only` its luma alone.
    pub(crate) fn average_into(
        &self,
        to: &mut Planes<'_>,
        first: usize,
        step: usize,
        luma_only: bool,
    ) {
        let [cb, cr] = &self.c;
        let planes = if luma_only { 1 } else { 3 };
        for (plane, data) in [&self.y, cb, cr].into_iter().take(planes).enumerate() {
            let size = if plane == 0 { 16 } else { 8 };
            let from = Source {
                data,
                at: first * MAX,
                stride: MAX * step,
            };
            simd::average(to.at(plane, (0, first), step), from, (size, size / step));
        }
    }
}

/// Where a macroblock's samples of each plane go: its place in the frame, or a [`Prediction`].
#[derive(Debug)]
pub(crate) struct Planes<'a>([Place<'a>; 3]);

impl<'a> Planes<'a> {
    /// The macroblock at (`mbx`, `mby`) of the picture on the lines `lines` of `frame`.
    #[inline]
    pub(crate) fn of(frame: &'a mut Frame, lines: Lines, (mbx, mby): (usize, usize)) -> Self {
        let [luma, cb, cr] = &mut frame.data;
        let [y, u, v] = frame.stride;
        let place = |data: &'a mut Vec<u8>, stride: usize, size: usize| Place {
            data,
            at: lines.at(mby * size, stride) + mbx * size,
            pitch: stride * lines.step,
        };
        Self([place(luma, y, 16), place(cb, u, 8), place(cr, v, 8)])
    }

    /// The samples of plane `plane` from (`x`, `y`) of the macroblock on, in every `step`th line.
    #[inline]
    pub(crate) fn at(&mut self, plane: usize, (x, y): (usize, usize), step: usize) -> Place<'_> {
        let [luma, cb, cr] = &mut self.0;
        let of = match plane {
            0 => luma,
            1 => cb,
            _ => cr,
        };
        within(of, (x, y), step)
    }

    /// The same of both colour difference planes.
    #[inline]
    pub(crate) fn chroma(&mut self, at: (usize, usize), step: usize) -> [Place<'_>; 2] {
        let [_, cb, cr] = &mut self.0;
        [within(cb, at, step), within(cr, at, step)]
    }
}

/// The samples from (`x`, `y`) of `place` on, in every `step`th line.
#[inline]
fn within<'b>(place: &'b mut Place<'_>, (x, y): (usize, usize), step: usize) -> Place<'b> {
    Place {
        at: place.at + y * place.pitch + x,
        pitch: place.pitch * step,
        data: place.data,
    }
}

/// What prediction needs of a picture.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Motion<'a> {
    pub(crate) c: &'a Coding,
    /// The rounding control value.
    pub(crate) rnd: i32,
    /// Macroblocks across and down.
    size: (usize, usize),
    /// Whether only luma is predicted.
    pub(crate) luma_only: bool,
}

impl<'a> Pic<'a> {
    /// What prediction needs of the picture.
    #[inline]
    pub(crate) fn motion(&self) -> Motion<'a> {
        Motion {
            c: self.c,
            rnd: self.rnd,
            size: (self.mb_w, self.mb_h),
            luma_only: self.luma_only,
        }
    }
}

impl Motion<'_> {
    #[inline]
    fn advanced(&self) -> bool {
        self.c.profile == Profile::Advanced
    }

    /// Plane `plane` of the progressive reference `frame`.
    #[inline]
    fn reference<'f>(&self, frame: &'f Frame, plane: usize) -> Reference<'f> {
        // The Advanced profile repeats the picture's own edge; the others that of its whole
        // macroblocks (clause 8.3.2).
        let size = if self.advanced() {
            (self.c.size.0 as usize, self.c.size.1 as usize)
        } else {
            (self.size.0 * 16, self.size.1 * 16)
        };
        Reference::new(frame, plane, size, Lines::FRAME, frame.interlaced)
    }

    /// The vector (`x`, `y`) of a block `unit` samples wide at (`px`, `py`), adjusted for
    /// prediction as the Simple and Main profiles do (figures 61, 62 and 73): a block wholly
    /// outside the picture is brought to its edge.
    #[inline]
    pub(crate) fn pull_back(
        &self,
        (x, y): (i32, i32),
        (px, py): (i32, i32),
        unit: i32,
    ) -> (i32, i32) {
        if self.advanced() {
            return (x, y);
        }
        let one = |v: i32, p: i32, size: i32| {
            let pos = p + (v >> 2);
            if pos < -unit {
                ((-unit - p) << 2) + (v & 3)
            } else if pos > size {
                ((size - p) << 2) + (v & 3)
            } else {
                v
            }
        };
        (
            one(x, px, self.size.0 as i32 * unit),
            one(y, py, self.size.1 as i32 * unit),
        )
    }

    /// [`Motion::pull_back`] of the colour difference vector of the macroblock at (`mbx`, `mby`).
    #[inline]
    pub(crate) fn pull_back_chroma(
        &self,
        mv: (i32, i32),
        (mbx, mby): (usize, usize),
    ) -> (i32, i32) {
        self.pull_back(mv, ((mbx * 8) as i32, (mby * 8) as i32), 8)
    }

    /// Predicts the luma block of `size` at (`ox`, `oy`) of the macroblock at (`mbx`, `mby`),
    /// displaced by `mv`, from `frame`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn luma(
        &self,
        frame: &Frame,
        (mbx, mby): (usize, usize),
        (ox, oy): (usize, usize),
        mv: (i32, i32),
        size: (usize, usize),
        bicubic: bool,
        out: &mut Planes<'_>,
    ) {
        let (px, py) = ((mbx * 16) as i32, (mby * 16) as i32);
        let mv = self.pull_back(mv, (px, py), 16);
        let r = self.reference(frame, 0);
        let at = ((px + ox as i32) * 4 + mv.0, (py + oy as i32) * 4 + mv.1);
        mc::luma(&r, at, size, bicubic, self.rnd, out.at(0, (ox, oy), 1));
    }

    /// Predicts both 8 × 8 colour difference blocks of the macroblock at (`mbx`, `mby`),
    /// displaced by `mv` (a colour difference vector), from `frame`.
    pub(crate) fn chroma(
        &self,
        frame: &Frame,
        (mbx, mby): (usize, usize),
        mv: (i32, i32),
        out: &mut Planes<'_>,
    ) {
        if self.luma_only {
            return;
        }
        let r = [self.reference(frame, 1), self.reference(frame, 2)];
        let at = ((mbx * 32) as i32 + mv.0, (mby * 32) as i32 + mv.1);
        mc::chroma(r, at, (8, 8), self.rnd, out.chroma((0, 0), 1));
    }

    /// Predicts a B macroblock from one anchor with the vector `mv`: its luma, and its colour
    /// difference blocks with the vector derived from the luma's as adjusted (clause 8.4.6.1).
    pub(crate) fn macroblock(
        &self,
        frame: &Frame,
        at: (usize, usize),
        mv: Mv,
        bicubic: bool,
        out: &mut Planes<'_>,
    ) {
        let place = ((at.0 * 16) as i32, (at.1 * 16) as i32);
        let v = self.pull_back((i32::from(mv.x), i32::from(mv.y)), place, 16);
        self.luma(frame, at, (0, 0), v, (16, 16), bicubic, out);
        self.chroma(frame, at, chroma_mv(v.0, v.1, self.c.fast_uv_mc), out);
    }
}
