//! The macroblock layer of interlaced frame B pictures (clause 10.8, table 92).

use crate::b_mb::{Mode as Direction, fraction};
use crate::block::Damaged;
use crate::frame::Frame;
use crate::frame_mb::Mode;
use crate::frame_mv::Target;
use crate::mc::MAX;
use crate::pic::Pic;
use crate::predict::Prediction;
use crate::state::{Mv, MvType, of, of_mut};

/// Takes `from`'s lines of one field (or all, where `field` is None) into `to`, or averages
/// them into it where `average`.
fn merge(to: &mut [u8; MAX * MAX], from: &[u8; MAX * MAX], field: Option<bool>, average: bool) {
    for (j, (t, f)) in to.chunks_mut(MAX).zip(from.chunks(MAX)).enumerate() {
        if field.is_some_and(|bottom| (j % 2 == 1) != bottom) {
            continue;
        }
        for (t, &f) in t.iter_mut().zip(f) {
            *t = if average {
                ((u16::from(*t) + u16::from(f) + 1) >> 1) as u8
            } else {
                f
            };
        }
    }
}

/// A B macroblock's vectors: forward then backward, each for the top field (or the whole
/// macroblock) and the bottom field, and which of them its prediction uses.
#[derive(Debug, Clone, Copy, Default)]
struct Vectors {
    mv: [[Mv; 2]; 2],
    used: [[bool; 2]; 2],
}

impl Vectors {
    /// Sets the vector of one direction and field, as one the prediction uses.
    fn set(&mut self, back: bool, bottom: bool, mv: Mv) {
        *of_mut(of_mut(&mut self.mv, back), bottom) = mv;
        *of_mut(of_mut(&mut self.used, back), bottom) = true;
    }

    /// Sets one direction's vector for both fields.
    fn set_both(&mut self, back: bool, mv: Mv) {
        self.set(back, false, mv);
        self.set(back, true, mv);
    }

    fn get(&self, back: bool, bottom: bool) -> Mv {
        of(&of(&self.mv, back), bottom)
    }
}

/// What a B macroblock's header says before its vectors.
#[derive(Debug, Clone, Copy)]
struct Shape {
    direction: Direction,
    /// Whether it has two field vectors each way, not one for the macroblock.
    two: bool,
    /// `MVSW`: the bottom field predicts the other way.
    switched: bool,
    skipped: bool,
    mv_present: bool,
}

impl Pic<'_> {
    /// The direct mode vectors of the macroblock at `at` (clause 10.8.6.6), from the top and
    /// bottom vectors of the macroblock at its place in the later anchor: those of that
    /// macroblock's blocks 0 and 2. A macroblock that isn't `two` takes the top one for both.
    fn frame_direct(&self, at: (usize, usize), two: bool) -> Vectors {
        let (_, factor) = fraction(self.h.bfraction);
        let mut out = Vectors::default();
        for bottom in [false, true] {
            let row = at.1 * 2 + usize::from(bottom && two);
            let i = row * self.mb_w * 2 + at.0 * 2;
            let mv = self.colocated.get(i).copied().unwrap_or_default();
            let scale = |v: i16, f: i32| ((i32::from(v) * f + 128) >> 8) as i16;
            for (back, f) in [(false, factor), (true, factor - 256)] {
                let scaled = Mv {
                    x: scale(mv.x, f),
                    y: scale(mv.y, f),
                    ..Mv::default()
                };
                out.set(back, bottom, scaled);
            }
        }
        out
    }

    /// Stores one direction's vectors (the top field's or the macroblock's, then the bottom
    /// field's) in its prediction context.
    fn store_pair(&mut self, at: (usize, usize), mvs: [Mv; 2], back: bool) {
        let [top, bottom] = mvs;
        self.store_frame_mv(at, Target::Field(false), top, back);
        self.store_frame_mv(at, Target::Field(true), bottom, back);
    }

    /// Decodes the macroblock at (`mbx`, `mby`) of an interlaced frame B picture.
    pub(crate) fn frame_b_mb(&mut self, mbx: usize, mby: usize) -> Result<(), Damaged> {
        let index = mby * self.mb_w + mbx;
        let at = (mbx, mby);
        let h = self.h;
        let skipped = self.plane_bit(h.planes.skipmb.as_ref(), index);
        let slice = self.slice_top as u16;
        if let Some(mb) = self.mb_mut(mbx, mby) {
            mb.decoded = true;
            mb.skipped = skipped;
            mb.slice = slice;
        }
        let mode = if skipped {
            Mode {
                mv_type: MvType::OneMv,
                mv_present: false,
                coded: false,
                field_tx: false,
            }
        } else {
            match self.read_frame_mode()? {
                Some(mode) => mode,
                None => return self.frame_p_intra(mbx, mby),
            }
        };
        let two = mode.mv_type == MvType::TwoField;
        if let Some(mb) = self.mb_mut(mbx, mby) {
            mb.mv_type = mode.mv_type;
            mb.field_tx = mode.field_tx;
        }
        let direct = self.plane_bit(h.planes.directmb.as_ref(), index);
        let mut direction = Direction::Direct;
        if !direct {
            // Table 57: the short code names the nearer anchor's direction.
            let ((n, d), _) = fraction(h.bfraction);
            let late = n * 2 >= d;
            direction = if !self.bits.bit() {
                if late {
                    Direction::Backward
                } else {
                    Direction::Forward
                }
            } else if !self.bits.bit() {
                if late {
                    Direction::Forward
                } else {
                    Direction::Backward
                }
            } else {
                Direction::Interpolated
            };
        }
        let one_way = matches!(direction, Direction::Forward | Direction::Backward);
        let shape = Shape {
            direction,
            two,
            switched: two && one_way && self.bits.bit(),
            skipped,
            mv_present: mode.mv_present,
        };
        let cbp = if mode.coded {
            self.read_interlace_cbp()?
        } else {
            0
        };
        let vectors = self.frame_b_vectors(at, &shape)?;
        self.fill_b_vectors(at, &shape, &vectors);
        let mut prediction = Prediction::default();
        for (back, frame) in [(false, self.fwd), (true, self.bwd)] {
            if let Some(frame) = frame {
                self.predict_b_frame(frame, at, two, &vectors, back, &mut prediction);
            }
        }
        self.frame_residual(at, cbp, mode.field_tx, &prediction)
    }

    /// Reads a B macroblock's vectors (clause 10.8.6.1.5).
    fn frame_b_vectors(&mut self, at: (usize, usize), shape: &Shape) -> Result<Vectors, Damaged> {
        let h = self.h;
        let Shape { direction, two, .. } = *shape;
        // Which vectors have differentials, in the order they come, the first in bit 3.
        let pattern = match (direction, two) {
            (Direction::Direct, _) => 0,
            _ if shape.skipped => 0,
            (Direction::Interpolated, false) | (Direction::Forward | Direction::Backward, true) => {
                let table = self.t.modes.two_mv_bp.get(usize::from(h.two_mv_bp_tab & 3));
                table.ok_or(Damaged)?.read(&mut self.bits).ok_or(Damaged)? << 2
            }
            (Direction::Interpolated, true) => {
                let table = self
                    .t
                    .modes
                    .four_mv_bp
                    .get(usize::from(h.four_mv_bp_tab & 3));
                table.ok_or(Damaged)?.read(&mut self.bits).ok_or(Damaged)?
            }
            _ => u32::from(shape.mv_present) << 3,
        };
        let present = |i: u32| pattern >> (3 - i) & 1 == 1;
        let mut v = Vectors::default();
        match direction {
            Direction::Direct => v = self.frame_direct(at, two),
            Direction::Interpolated if !two => {
                // Forward, then backward.
                for back in [false, true] {
                    let mv = self.frame_mv(at, Target::Frame, present(u32::from(back)), back)?;
                    v.set_both(back, mv);
                }
            }
            Direction::Interpolated => {
                // Top forward, top backward, bottom forward, bottom backward.
                for bottom in [false, true] {
                    for back in [false, true] {
                        let i = u32::from(bottom) * 2 + u32::from(back);
                        let mv = self.frame_mv(at, Target::Field(bottom), present(i), back)?;
                        v.set(back, bottom, mv);
                    }
                }
            }
            Direction::Forward | Direction::Backward => {
                let back = direction == Direction::Backward;
                if !two {
                    let mv = self.frame_mv(at, Target::Frame, present(0), back)?;
                    v.set_both(back, mv);
                } else {
                    for bottom in [false, true] {
                        // The bottom field goes the other way where `MVSW` says so.
                        let back = back != (bottom && shape.switched);
                        let target = Target::Field(bottom);
                        let mv = self.frame_mv(at, target, present(u32::from(bottom)), back)?;
                        v.set(back, bottom, mv);
                    }
                }
            }
        }
        Ok(v)
    }

    /// Stores a B macroblock's vectors in the two prediction contexts, filling what it didn't
    /// code (clause 10.8.6.7.1): the other direction of a one-way macroblock gets what a field
    /// vector would have been predicted as.
    fn fill_b_vectors(&mut self, at: (usize, usize), shape: &Shape, v: &Vectors) {
        match shape.direction {
            Direction::Direct | Direction::Interpolated => {
                for back in [false, true] {
                    self.store_pair(at, of(&v.mv, back), back);
                }
            }
            direction if shape.switched => {
                // Each direction's one vector fills both of its fields.
                let top_back = direction == Direction::Backward;
                self.store_pair(at, [v.get(top_back, false); 2], top_back);
                self.store_pair(at, [v.get(!top_back, true); 2], !top_back);
            }
            direction => {
                let back = direction == Direction::Backward;
                self.store_pair(at, of(&v.mv, back), back);
                let grid = if back { &self.st.mv } else { &self.st.mv_back };
                let predicted = |target| {
                    let (x, y) = self.predict_frame_mv(grid, at, target);
                    Mv {
                        x: x as i16,
                        y: y as i16,
                        ..Mv::default()
                    }
                };
                let top = predicted(Target::Field(false));
                let bottom = if shape.two {
                    predicted(Target::Field(true))
                } else {
                    top
                };
                self.store_pair(at, [top, bottom], !back);
            }
        }
    }

    /// Adds one anchor's part to a B macroblock's prediction: the fields its direction is
    /// used for, averaged into what the other anchor gave where both predict a field.
    fn predict_b_frame(
        &self,
        frame: &Frame,
        at: (usize, usize),
        two: bool,
        v: &Vectors,
        back: bool,
        out: &mut Prediction,
    ) {
        let (used, other) = (of(&v.used, back), of(&v.used, !back));
        if used == [false; 2] {
            return;
        }
        let mut part = Prediction::default();
        if two {
            for bottom in [false, true].into_iter().filter(|&b| of(&used, b)) {
                self.predict_frame_field(frame, at, bottom, v.get(back, bottom), &mut part);
            }
        } else {
            self.predict_frame_whole(frame, at, v.get(back, false), &mut part);
        }
        for bottom in [false, true].into_iter().filter(|&b| of(&used, b)) {
            // The backward anchor comes second: it meets what the forward one gave.
            let average = back && of(&other, bottom);
            merge(&mut out.y, &part.y, Some(bottom), average);
            for (to, from) in out.c.iter_mut().zip(&part.c) {
                merge(to, from, Some(bottom), average);
            }
        }
    }
}
