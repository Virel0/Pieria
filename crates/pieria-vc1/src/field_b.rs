//! The macroblock layer of interlaced field B pictures (clause 10.4.5, table 95): forward,
//! backward, interpolated and direct macroblocks, and the two sets of vectors they predict
//! theirs from (10.4.6).

use crate::b_mb::{Mode, fraction};
use crate::block::Damaged;
use crate::field::FieldMode;
use crate::field_mv::{Diff, Scale};
use crate::mc;
use crate::pic::Pic;
use crate::predict::Prediction;
use crate::state::Mv;

impl Pic<'_> {
    /// The scalings of a B field's forward and backward predictors, by the frames between it
    /// and each anchor (clauses 10.4.6.2 and 10.4.6.3).
    fn b_scales(&self) -> (Scale, Scale) {
        let (second, distance) = self
            .field
            .as_ref()
            .map_or((false, 0), |f| (f.h.second, i32::from(f.anchor_distance)));
        let (_, factor) = fraction(self.h.bfraction);
        let forward = (factor * distance) >> 8;
        let backward = (distance - forward - 1).max(0);
        (
            Scale::forward(second, forward.clamp(0, 3) as u8),
            Scale::backward(second, backward.clamp(0, 3) as u8),
        )
    }

    /// The direct mode vectors of the macroblock at `at`, forward and backward: the vector of
    /// the macroblock at its place in the later anchor's field of the same parity, scaled
    /// (figure 126), into the field that vector refers to.
    fn field_direct(&self, at: (usize, usize)) -> (Mv, Mv) {
        let Some(field) = self.field.as_ref() else {
            return (Mv::default(), Mv::default());
        };
        let motion = field.colocated;
        let index = at.1 * self.mb_w + at.0;
        let colocated = motion.mvs.get(index).copied().unwrap_or_default();
        let (_, factor) = fraction(self.h.bfraction);
        let from = if motion.halfpel { 2 } else { 1 };
        let (round, shift) = if self.halfpel() { (255, 9) } else { (128, 8) };
        let scaled = |f: i32| Mv {
            x: ((i32::from(colocated.x) * from * f + round) >> shift) as i16,
            y: ((i32::from(colocated.y) * from * f + round) >> shift) as i16,
            intra: false,
            opposite: colocated.opposite,
        };
        (scaled(factor), scaled(factor - 256))
    }

    /// How an inter macroblock predicts: by `FORWARDMB`, or by `BMVTYPE` (table 110), which a
    /// macroblock of four vectors doesn't code.
    fn field_b_mode(&mut self, index: usize, four: bool) -> Mode {
        let h = self.h;
        if self.plane_bit(h.planes.forwardmb.as_ref(), index) {
            Mode::Forward
        } else if four || !self.bits.bit() {
            Mode::Backward
        } else if self.bits.bit() {
            Mode::Interpolated
        } else {
            Mode::Direct
        }
    }

    /// Decodes and stores the vectors of a macroblock of one vector, `coded` saying whether
    /// `BMV1` is.
    fn field_b_one(&mut self, at: (usize, usize), mode: Mode, coded: bool) -> Result<(), Damaged> {
        let (forward_scale, backward_scale) = self.b_scales();
        let second = mode == Mode::Interpolated && self.bits.bit();
        let first = if coded && mode != Mode::Direct {
            self.field_mv_data()?
        } else {
            Diff::default()
        };
        let none = Diff::default();
        let (forward, backward) = match mode {
            Mode::Direct => self.field_direct(at),
            // The vector that isn't coded is the other set's dominant predictor.
            Mode::Forward => (
                self.field_mv(false, at, 0, true, &first, &forward_scale, false),
                self.field_mv(true, at, 0, true, &none, &backward_scale, false),
            ),
            Mode::Backward => (
                self.field_mv(false, at, 0, true, &none, &forward_scale, false),
                self.field_mv(true, at, 0, true, &first, &backward_scale, false),
            ),
            Mode::Interpolated => {
                let other = if second {
                    self.field_mv_data()?
                } else {
                    Diff::default()
                };
                (
                    self.field_mv(false, at, 0, true, &first, &forward_scale, false),
                    self.field_mv(true, at, 0, true, &other, &backward_scale, false),
                )
            }
        };
        Self::store_mv(&mut self.st.mv, self.mb_w, at, 0, true, forward);
        Self::store_mv(&mut self.st.mv_back, self.mb_w, at, 0, true, backward);
        Ok(())
    }

    /// Decodes and stores the vectors of a macroblock of four, forward or `back`ward.
    fn field_b_four(&mut self, at: (usize, usize), back: bool) -> Result<(), Damaged> {
        let (forward_scale, backward_scale) = self.b_scales();
        let (own, other) = if back {
            (backward_scale, forward_scale)
        } else {
            (forward_scale, backward_scale)
        };
        let pattern = self.read_four_mv_pattern()?;
        for blk in 0..4 {
            let d = if pattern >> (3 - blk) & 1 == 1 {
                self.field_mv_data()?
            } else {
                Diff::default()
            };
            let mv = self.field_mv(back, at, blk, false, &d, &own, false);
            let grid = if back {
                &mut self.st.mv_back
            } else {
                &mut self.st.mv
            };
            Self::store_mv(grid, self.mb_w, at, blk, false, mv);
        }
        // The other set takes its dominant predictor, as for a macroblock of one vector.
        let fill = self.field_mv(!back, at, 0, true, &Diff::default(), &other, false);
        let grid = if back {
            &mut self.st.mv
        } else {
            &mut self.st.mv_back
        };
        Self::store_mv(grid, self.mb_w, at, 0, true, fill);
        Ok(())
    }

    /// Decodes the macroblock at (`mbx`, `mby`) of a field B picture.
    pub(crate) fn field_b_mb(&mut self, mbx: usize, mby: usize) -> Result<(), Damaged> {
        let at = (mbx, mby);
        let mode = self.read_field_mode()?;
        let slice = self.slice_top as u16;
        let four = matches!(mode, FieldMode::FourMv { .. });
        if let Some(mb) = self.mb_mut(mbx, mby) {
            mb.decoded = true;
            mb.slice = slice;
            mb.four_mv = four;
        }
        let cbp = match mode {
            FieldMode::Intra { cbp } => return self.field_intra_mb(at, cbp),
            FieldMode::OneMv { cbp, .. } | FieldMode::FourMv { cbp } => cbp,
        };
        let predict = self.field_b_mode(mby * self.mb_w + mbx, four);
        match mode {
            FieldMode::OneMv { mv, .. } => self.field_b_one(at, predict, mv)?,
            _ => self.field_b_four(at, predict == Mode::Backward)?,
        }
        let mut prediction = Prediction::default();
        let (forward, backward) = (self.mb_mvs(at, false), self.mb_mvs(at, true));
        match predict {
            Mode::Forward => {
                self.predict_field_mb(at, &forward, four, false, &mut prediction);
            }
            Mode::Backward => {
                self.predict_field_mb(at, &backward, four, true, &mut prediction);
            }
            Mode::Interpolated | Mode::Direct => {
                self.predict_field_mb(at, &forward, false, false, &mut prediction);
                let mut other = Prediction::default();
                self.predict_field_mb(at, &backward, false, true, &mut other);
                mc::average(&mut prediction.y, &other.y);
                for (a, b) in prediction.c.iter_mut().zip(&other.c) {
                    mc::average(a, b);
                }
            }
        }
        self.field_residual(at, cbp, &prediction)
    }
}
