//! Predicting a progressive macroblock's samples from a reference frame (clause 8.3.6.5),
//! and writing them, with the residual of its coded blocks, to the frame.

use pieria_headers::vc1::MvMode;

use crate::frame::{Frame, Lines, add_block};
use crate::mc::{self, MAX, Reference};
use crate::pic::Pic;
use crate::transform::Block;

/// A macroblock's prediction: its luma, 16 samples a row, and its colour difference blocks.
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

impl Pic<'_> {
    /// Plane `plane` of the progressive reference `frame`.
    #[inline]
    pub(crate) fn reference<'f>(&self, frame: &'f Frame, plane: usize) -> Reference<'f> {
        // The Advanced profile repeats the picture's own edge; the others that of its whole
        // macroblocks (clause 8.3.2).
        let size = if self.advanced() {
            (self.c.size.0 as usize, self.c.size.1 as usize)
        } else {
            (self.mb_w * 16, self.mb_h * 16)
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
            one(x, px, self.mb_w as i32 * unit),
            one(y, py, self.mb_h as i32 * unit),
        )
    }

    /// Predicts the luma block of `size` at (`px`, `py`), displaced by `mv`, from `frame`,
    /// into `out` at (`ox`, `oy`) of the macroblock's 16 × 16.
    pub(crate) fn predict_luma(
        &self,
        frame: &Frame,
        (px, py): (usize, usize),
        mv: (i32, i32),
        size: (usize, usize),
        out: &mut [u8; MAX * MAX],
        (ox, oy): (usize, usize),
    ) {
        let (mbx, mby) = ((px & !15) as i32, (py & !15) as i32);
        let mv = self.pull_back(mv, (mbx, mby), 16);
        let r = self.reference(frame, 0);
        let bicubic = self.mv_mode() != MvMode::HalfPelBilinear;
        let at = (px as i32 * 4 + mv.0, py as i32 * 4 + mv.1);
        if size == (16, 16) {
            mc::luma(&r, at, size, bicubic, self.rnd, out);
            return;
        }
        let mut part = [0u8; MAX * MAX];
        mc::luma(&r, at, size, bicubic, self.rnd, &mut part);
        for (j, row) in part.chunks(MAX).take(size.1).enumerate() {
            let start = (oy + j) * MAX + ox;
            if let (Some(dst), Some(src)) = (out.get_mut(start..start + size.0), row.get(..size.0))
            {
                dst.copy_from_slice(src);
            }
        }
    }

    /// Predicts both 8 × 8 colour difference blocks of the macroblock at (`mbx`, `mby`),
    /// displaced by `mv` (a colour difference vector), from `frame`.
    pub(crate) fn predict_chroma(
        &self,
        frame: &Frame,
        (mbx, mby): (usize, usize),
        mv: (i32, i32),
        out: &mut [[u8; MAX * MAX]; 2],
    ) {
        let (px, py) = ((mbx * 8) as i32, (mby * 8) as i32);
        let mv = self.pull_back(mv, (px, py), 8);
        for (plane, out) in out.iter_mut().enumerate() {
            let r = self.reference(frame, plane + 1);
            mc::bilinear(&r, (px * 4 + mv.0, py * 4 + mv.1), (8, 8), self.rnd, out);
        }
    }

    /// Writes block `blk`'s part of `prediction` to the frame, for the macroblock at (`mbx`,
    /// `mby`), and adds `residual` where the block has one.
    pub(crate) fn write_inter(
        &mut self,
        (mbx, mby): (usize, usize),
        blk: usize,
        prediction: &Prediction,
        residual: Option<&Block>,
    ) {
        let (plane, start, pitch) = self.block_place(mbx, mby, blk);
        let (data, _) = self.cur.plane_mut(plane);
        let (source, x, y) = match blk {
            0..=3 => (&prediction.y, (blk & 1) * 8, (blk >> 1) * 8),
            4 => (&prediction.c[0], 0, 0),
            _ => (&prediction.c[1], 0, 0),
        };
        for j in 0..8 {
            let from = (y + j) * MAX + x;
            if let (Some(dst), Some(src)) = (
                data.get_mut(start + j * pitch..start + j * pitch + 8),
                source.get(from..from + 8),
            ) {
                dst.copy_from_slice(src);
            }
        }
        if let Some(residual) = residual {
            add_block(data, start, pitch, residual);
        }
    }
}
