//! Macroblocks whose syntax is read and whose samples are still to be made: a slice in raster
//! order reads a few macroblocks, then reconstructs them, so the code that reads and the code
//! that predicts and transforms each run for several macroblocks in a row rather than by
//! turns. Together they are several times a small processor's instruction cache, and taking
//! turns each macroblock fetches both again and again
//! (`docs/benchmarks/2026-12-29-h264-cpu-batches.md`).
//!
//! Nothing a macroblock's syntax needs comes from its neighbours' samples, and what its
//! reconstruction needs of the slice is in the picture's grids, but `QPY` and its coefficients,
//! which wait here. Each macroblock is reconstructed, and then counted as decoded, in the order
//! it was read, so rows are filtered and published as before: a row's last macroblock is the
//! last of those waiting. An MBAFF frame's macroblocks wait the same way, a pair row at most:
//! the macroblocks a macroblock predicts from lie in its own pair or in pairs before it
//! (table 6-4), never in one read after it.

use super::Slice;
use crate::inter;
use crate::mbtype::{MbType, Shape};
use crate::picture::{Current, Pairs, Raster};
use crate::recon::{self, Coeffs};
use crate::rows::Rows;
use crate::sample::Kept;

/// How many macroblocks wait at most: enough to share the fetching of the code among them,
/// few enough for their coefficients to stay in the first-level data cache where few are coded.
pub(crate) const MOST: usize = 32;

/// What is left to do for a macroblock whose syntax is read.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Left {
    /// Reconstruction, of a macroblock of this type and split so.
    Coded(MbType, Option<Shape>),
    /// Inter prediction alone, of a skipped macroblock split so.
    Skipped(Option<Shape>),
    /// Nothing: its samples are written (I_PCM).
    Nothing,
}

/// A macroblock waiting: its place, the `QPY` it was read with, what is left to do, and in an
/// MBAFF frame whether it is a field macroblock and of which parity ([`Slice::mb_parity`]).
#[derive(Debug, Clone, Copy)]
struct Waiting {
    mb: usize,
    qp: i32,
    left: Left,
    parity: Option<bool>,
}

/// The macroblocks waiting, each with coefficients of its own.
#[derive(Debug)]
pub(crate) struct Batch {
    coeffs: Vec<Coeffs>,
    waiting: [Waiting; MOST],
    len: usize,
}

impl Default for Batch {
    fn default() -> Self {
        let none = Waiting {
            mb: 0,
            qp: 0,
            left: Left::Nothing,
            parity: None,
        };
        Self {
            coeffs: vec![Coeffs::default(); MOST],
            waiting: [none; MOST],
            len: 0,
        }
    }
}

impl Batch {
    /// The coefficients of the macroblock read next.
    #[inline]
    pub(crate) fn coeffs(&mut self) -> Option<&mut Coeffs> {
        self.coeffs.get_mut(self.len)
    }

    /// Clears every macroblock's coefficients and forgets those waiting: a block that broke
    /// off may have left levels its macroblock never cleared.
    pub(crate) fn reset(&mut self) {
        self.coeffs.fill(Coeffs::default());
        self.len = 0;
    }

    /// Has macroblock `mb`, read with `QPY` `qp`, wait. Says whether no more can.
    #[inline]
    pub(crate) fn push(&mut self, mb: usize, qp: i32, left: Left) -> bool {
        self.push_as(mb, qp, left, None)
    }

    /// [`Batch::push`] for a macroblock of an MBAFF frame, a field macroblock of parity
    /// `parity` or a frame macroblock.
    #[inline]
    pub(crate) fn push_as(&mut self, mb: usize, qp: i32, left: Left, parity: Option<bool>) -> bool {
        if let Some(w) = self.waiting.get_mut(self.len) {
            *w = Waiting {
                mb,
                qp,
                left,
                parity,
            };
            self.len += 1;
        }
        self.len >= MOST
    }

    /// [`Batch::run`] for the macroblocks of an MBAFF frame, each reconstructed as the kind of
    /// macroblock it was read as. The slice is left at the last one's.
    pub(crate) fn run_pairs<S: Kept>(
        &mut self,
        s: &mut Slice<'_>,
        pic: &mut Current,
        rows: &mut Rows<'_>,
        but_last: bool,
    ) {
        let waiting = self.waiting.get(..self.len).unwrap_or_default();
        let counted = self.len - usize::from(but_last && self.len > 0);
        for (i, (w, c)) in waiting.iter().zip(&mut self.coeffs).enumerate() {
            s.mb_parity = w.parity;
            pic.enter(w.mb);
            match w.left {
                Left::Coded(ty, shape) => {
                    recon::macroblock::<Pairs<S>>(s, pic, w.mb, (ty, shape), w.qp, c);
                }
                Left::Skipped(shape) => inter::predict::<S>(s, pic, w.mb, shape),
                Left::Nothing => {}
            }
            if i < counted {
                rows.decoded(pic, w.mb);
            }
        }
        self.len = 0;
    }

    /// Makes the samples of the macroblocks waiting and counts each as decoded in `rows`, in
    /// the order they were read; the last isn't counted where `but_last`: a macroblock found to
    /// have read past its slice's data is reconstructed as before and then taken back.
    pub(crate) fn run<S: Kept>(
        &mut self,
        s: &Slice<'_>,
        pic: &mut Current,
        rows: &mut Rows<'_>,
        but_last: bool,
    ) {
        let waiting = self.waiting.get(..self.len).unwrap_or_default();
        let counted = self.len - usize::from(but_last && self.len > 0);
        for (i, (w, c)) in waiting.iter().zip(&mut self.coeffs).enumerate() {
            pic.enter(w.mb);
            match w.left {
                Left::Coded(ty, shape) => {
                    recon::macroblock::<Raster<S>>(s, pic, w.mb, (ty, shape), w.qp, c);
                }
                Left::Skipped(shape) => inter::predict::<S>(s, pic, w.mb, shape),
                Left::Nothing => {}
            }
            if i < counted {
                rows.decoded(pic, w.mb);
            }
        }
        self.len = 0;
    }
}
