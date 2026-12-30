//! The macroblock layer of interlaced frame B pictures (clause 10.8, table 92).

use crate::b_mb::{Mode as Direction, fraction};
use crate::block::Damaged;
use crate::frame::Frame;
use crate::frame_mb::Mode;
use crate::frame_mv::Target;
use crate::mc::MAX;
use crate::pic::Pic;
use crate::predict::Prediction;
use crate::state::{Mv, MvType};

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

impl Pic<'_> {
    /// The direct mode vectors of the macroblock at `at`: forward then backward, each for the
    /// top field and the bottom one (clause 10.8.6.6).
    fn frame_direct(&self, at: (usize, usize)) -> [[Mv; 2]; 2] {
        let (_, factor) = fraction(self.h.bfraction);
        let mut out = [[Mv::default(); 2]; 2];
        for field in 0..2 {
            // The later anchor's top and bottom vectors lie at its macroblock's blocks 0, 2.
            let i = (at.1 * 2 + field) * self.mb_w * 2 + at.0 * 2;
            let mv = self.colocated.get(i).copied().unwrap_or_default();
            let scale = |v: i16, f: i32| ((i32::from(v) * f + 128) >> 8) as i16;
            out[0][field] = Mv {
                x: scale(mv.x, factor),
                y: scale(mv.y, factor),
                ..Mv::default()
            };
            out[1][field] = Mv {
                x: scale(mv.x, factor - 256),
                y: scale(mv.y, factor - 256),
                ..Mv::default()
            };
        }
        out
    }

    /// Stores `mvs` (the top field's or the macroblock's vector, then the bottom field's) as
    /// the macroblock's forward or `back`ward vectors.
    fn store_pair(&mut self, at: (usize, usize), mvs: [Mv; 2], back: bool) {
        self.store_frame_mv(at, Target::Field(false), mvs[0], back);
        self.store_frame_mv(at, Target::Field(true), mvs[1], back);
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
                None => return self.frame_inter_intra_mb_b(mbx, mby),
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
        let switched = two && one_way && self.bits.bit();
        let cbp = if mode.coded {
            self.read_interlace_cbp()?
        } else {
            0
        };
        // Which vectors have differentials, in the order they come, the first in bit 3.
        let pattern = match (direction, two) {
            (Direction::Direct, _) => 0,
            _ if skipped => 0,
            (Direction::Interpolated, false) | (Direction::Forward | Direction::Backward, true) => {
                let table = self.t.two_mv_bp.get(usize::from(h.two_mv_bp_tab & 3));
                table.ok_or(Damaged)?.read(&mut self.bits).ok_or(Damaged)? << 2
            }
            (Direction::Interpolated, true) => {
                let table = self.t.four_mv_bp.get(usize::from(h.four_mv_bp_tab & 3));
                table.ok_or(Damaged)?.read(&mut self.bits).ok_or(Damaged)?
            }
            _ => u32::from(mode.mv_present) << 3,
        };
        let present = |i: u32| pattern >> (3 - i) & 1 == 1;
        // The vectors: [forward, backward] by [top field or macroblock, bottom field], and
        // which the prediction uses, likewise.
        let mut mvs = [[Mv::default(); 2]; 2];
        let mut used = [[false; 2]; 2];
        match direction {
            Direction::Direct => {
                mvs = self.frame_direct(at);
                if !two {
                    // A 1-MV macroblock has one vector each way: the top one.
                    mvs = mvs.map(|m| [m[0]; 2]);
                }
                used = [[true; 2]; 2];
            }
            Direction::Interpolated if !two => {
                for back in [false, true] {
                    let mv = self.frame_mv(at, Target::Frame, present(u32::from(back)), back)?;
                    mvs[usize::from(back)] = [mv; 2];
                }
                used = [[true; 2]; 2];
            }
            Direction::Interpolated => {
                // Top forward, top backward, bottom forward, bottom backward.
                for bottom in [false, true] {
                    for back in [false, true] {
                        let i = u32::from(bottom) * 2 + u32::from(back);
                        let target = Target::Field(bottom);
                        let mv = self.frame_mv(at, target, present(i), back)?;
                        self.store_frame_mv(at, target, mv, back);
                        mvs[usize::from(back)][usize::from(bottom)] = mv;
                    }
                }
                used = [[true; 2]; 2];
            }
            Direction::Forward | Direction::Backward => {
                let back = direction == Direction::Backward;
                if !two {
                    let mv = self.frame_mv(at, Target::Frame, present(0), back)?;
                    mvs[usize::from(back)] = [mv; 2];
                    used[usize::from(back)] = [true; 2];
                } else {
                    for bottom in [false, true] {
                        // The bottom field goes the other way where `MVSW` says so.
                        let back = back != (bottom && switched);
                        let target = Target::Field(bottom);
                        let mv = self.frame_mv(at, target, present(u32::from(bottom)), back)?;
                        self.store_frame_mv(at, target, mv, back);
                        mvs[usize::from(back)][usize::from(bottom)] = mv;
                        used[usize::from(back)][usize::from(bottom)] = true;
                    }
                }
            }
        }
        self.fill_b_vectors(at, direction, two, switched, &mut mvs);
        let mut prediction = Prediction::default();
        let frames = [self.fwd, self.bwd];
        for (back, frame) in frames.into_iter().enumerate() {
            let Some(frame) = frame else {
                continue;
            };
            let other = used[1 - back];
            self.predict_b_frame(
                frame,
                at,
                two,
                mvs[back],
                used[back],
                other,
                back == 1,
                &mut prediction,
            );
        }
        self.frame_residual(at, cbp, mode.field_tx, &prediction)
    }

    /// An intra macroblock of a B picture: both prediction contexts get no vector.
    fn frame_inter_intra_mb_b(&mut self, mbx: usize, mby: usize) -> Result<(), Damaged> {
        if let Some(mb) = self.mb_mut(mbx, mby) {
            mb.intra = 0x3F;
        }
        self.frame_p_intra(mbx, mby)
    }

    /// Stores a B macroblock's vectors in the two prediction contexts, filling what it didn't
    /// code (clause 10.8.6.7.1): the other direction of a one-way macroblock gets what a field
    /// vector would have been predicted as.
    fn fill_b_vectors(
        &mut self,
        at: (usize, usize),
        direction: Direction,
        two: bool,
        switched: bool,
        mvs: &mut [[Mv; 2]; 2],
    ) {
        match direction {
            Direction::Direct | Direction::Interpolated => {
                self.store_pair(at, mvs[0], false);
                self.store_pair(at, mvs[1], true);
            }
            _ if switched => {
                // Each direction's one vector fills both of its fields.
                let top_back = direction == Direction::Backward;
                let top = mvs[usize::from(top_back)][0];
                let bottom = mvs[usize::from(!top_back)][1];
                self.store_pair(at, [top; 2], top_back);
                self.store_pair(at, [bottom; 2], !top_back);
            }
            _ => {
                let back = direction == Direction::Backward;
                self.store_pair(at, mvs[usize::from(back)], back);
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
                let bottom = if two {
                    predicted(Target::Field(true))
                } else {
                    top
                };
                self.store_pair(at, [top, bottom], !back);
            }
        }
    }

    /// Adds one anchor's part to a B macroblock's prediction: the fields `used` of it, with
    /// `mvs`, averaged into what the `other` anchor gave where both predict a field.
    #[allow(clippy::too_many_arguments)]
    fn predict_b_frame(
        &self,
        frame: &Frame,
        at: (usize, usize),
        two: bool,
        mvs: [Mv; 2],
        used: [bool; 2],
        other: [bool; 2],
        second: bool,
        out: &mut Prediction,
    ) {
        if used == [false; 2] {
            return;
        }
        let mut part = Prediction::default();
        if two {
            for bottom in [false, true] {
                if used[usize::from(bottom)] {
                    self.predict_frame_field(
                        frame,
                        at,
                        bottom,
                        mvs[usize::from(bottom)],
                        &mut part,
                    );
                }
            }
        } else {
            self.predict_frame_whole(frame, at, mvs[0], &mut part);
        }
        for bottom in [false, true] {
            let i = usize::from(bottom);
            if !used[i] {
                continue;
            }
            let average = second && other[i];
            merge(&mut out.y, &part.y, Some(bottom), average);
            for (to, from) in out.c.iter_mut().zip(&part.c) {
                merge(to, from, Some(bottom), average);
            }
        }
    }
}
