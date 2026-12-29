//! How each macroblock is predicted (RFC 6386, 10, 11 and 16), read from a frame's first partition.

use crate::boolean::{Bits, What};
use crate::frame::Segments;
use crate::header::Header;
use crate::mvs::{Mv, Near, Neighbour, Reach, part_probs};
use crate::tables::{
    KEY_SUBMODE_PROBS, KEY_UV_PROBS, KEY_Y_PROBS, KEY_Y_TREE, MOTION_TREE, PART_TREE, SEGMENT_TREE,
    SPLIT_PROBS, SPLIT_TREE, SPLITS, SUBMODE_PROBS, SUBMODE_TREE, UV_TREE, Y_TREE, intra, motion,
    part, sub,
};

/// How a macroblock is predicted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Prediction {
    /// From the samples around it, the luma and the chroma in modes of [`intra`]; the luma's
    /// subblocks in those of `submodes` where the luma's is [`intra::B`].
    Intra { y: u8, uv: u8 },
    /// From another frame, by one vector.
    Whole(Mv),
    /// From another frame, by a vector for each quarter of it.
    Quarters,
    /// From another frame, by a vector for each subblock.
    Subblocks,
}

/// A macroblock's modes.
#[derive(Debug, Clone)]
pub(crate) struct Modes {
    pub(crate) segment: u8,
    /// Whether it says that it has no coefficients.
    pub(crate) skipped: bool,
    /// The frame it is predicted from, as [`Neighbour::reference`] numbers them.
    pub(crate) reference: u8,
    pub(crate) prediction: Prediction,
    /// Which of the loop filter's changes by mode applies, if any.
    pub(crate) filter_mode: Option<usize>,
    pub(crate) submodes: [u8; 16],
    /// The subblocks' vectors, where they have their own.
    pub(crate) mvs: [Mv; 16],
}

impl Modes {
    /// Whether the first coefficients of the luma's blocks are in a block of their own (13).
    pub(crate) fn second_order(&self) -> bool {
        match self.prediction {
            Prediction::Intra { y, .. } => y != intra::B,
            Prediction::Whole(_) => true,
            Prediction::Quarters | Prediction::Subblocks => false,
        }
    }
}

/// Reads macroblocks' modes in turn, keeping what later ones are read by.
pub(crate) struct Reader<'a> {
    h: &'a Header,
    mbs: [usize; 2],
    /// The segments of the frame's macroblocks: to be filled where the frame gives them.
    segments: &'a Segments,
    /// The macroblocks above the next one and those after it, and to the left of it: of the row
    /// above from the next one on, and of this row before it. One more at the start stands for
    /// what is left of the frame.
    row: Vec<Neighbour>,
    corner: Neighbour,
    /// The modes of the subblocks above and to the left, in a key frame.
    above: Vec<[u8; 4]>,
    left: [u8; 4],
}

/// The subblock mode that stands for a macroblock whose luma is predicted whole in mode `y`.
fn submode_of(y: u8) -> u8 {
    match y {
        intra::V => sub::VE,
        intra::H => sub::HE,
        intra::TM => sub::TM,
        _ => sub::DC,
    }
}

impl<'a> Reader<'a> {
    pub(crate) fn new(h: &'a Header, mbs: [usize; 2], segments: &'a Segments) -> Self {
        Self {
            h,
            mbs,
            segments,
            row: vec![Neighbour::default(); mbs[0] + 1],
            corner: Neighbour::default(),
            above: vec![[sub::DC; 4]; mbs[0]],
            left: [sub::DC; 4],
        }
    }

    /// Begins a row of macroblocks.
    pub(crate) fn begin_row(&mut self) {
        self.left = [sub::DC; 4];
        self.corner = Neighbour::default();
    }

    /// Reads the modes of the macroblock at `at`, across and down, into `modes`.
    pub(crate) fn read<B: Bits>(&mut self, bits: &mut B, at: [usize; 2], modes: &mut Modes) {
        bits.about(What::Modes);
        let h = self.h;
        let place = at[1] * self.mbs[0] + at[0];
        modes.segment = 0;
        if let Some(probs) = &h.segment_probs {
            modes.segment = bits.tree(&SEGMENT_TREE, probs);
            self.segments.set(place, modes.segment);
        } else if h.adjust.segmented {
            modes.segment = self.segments.get(place);
        }
        modes.skipped = h.coded_prob.is_some_and(|p| bits.read(p));
        modes.reference = 0;
        if h.key {
            self.key(bits, at[0], modes);
        } else if bits.read(h.intra_prob) {
            modes.reference = 1;
            if bits.read(h.last_prob) {
                modes.reference = 2 + u8::from(bits.read(h.golden_prob));
            }
            self.inter(bits, at, modes);
        } else {
            let y = bits.tree(&Y_TREE, &h.probs.y);
            if y == intra::B {
                for mode in &mut modes.submodes {
                    *mode = bits.tree(&SUBMODE_TREE, &SUBMODE_PROBS);
                }
            }
            let uv = bits.tree(&UV_TREE, &h.probs.uv);
            modes.prediction = Prediction::Intra { y, uv };
            modes.filter_mode = (y == intra::B).then_some(0);
            self.keep(at[0], Neighbour::default());
        }
    }

    /// Makes `mb` the macroblock left of the next one, and above the one below.
    fn keep(&mut self, column: usize, mb: Neighbour) {
        if let Some(slot) = self.row.get_mut(column + 1) {
            self.corner = std::mem::replace(slot, mb);
        }
    }

    /// Reads the modes of a key frame's macroblock.
    fn key<B: Bits>(&mut self, bits: &mut B, column: usize, modes: &mut Modes) {
        let y = bits.tree(&KEY_Y_TREE, &KEY_Y_PROBS);
        let mut none = [sub::DC; 4];
        let above = self.above.get_mut(column).unwrap_or(&mut none);
        if y == intra::B {
            for (row, left) in modes
                .submodes
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(&mut self.left)
            {
                for (mode, above) in row.iter_mut().zip(above.iter_mut()) {
                    let probs = KEY_SUBMODE_PROBS.get(usize::from(*above));
                    let probs = probs.and_then(|p| p.get(usize::from(*left)));
                    *mode = bits.tree(&SUBMODE_TREE, probs.unwrap_or(&SUBMODE_PROBS));
                    (*above, *left) = (*mode, *mode);
                }
            }
        } else {
            (*above, self.left) = ([submode_of(y); 4], [submode_of(y); 4]);
        }
        let uv = bits.tree(&UV_TREE, &KEY_UV_PROBS);
        modes.prediction = Prediction::Intra { y, uv };
        modes.filter_mode = (y == intra::B).then_some(0);
    }

    /// Reads the vectors of a macroblock predicted from another frame.
    fn inter<B: Bits>(&mut self, bits: &mut B, at: [usize; 2], modes: &mut Modes) {
        let none = Neighbour::default();
        let left = self.row.get(at[0]).copied().unwrap_or(none);
        let above = self.row.get(at[0] + 1).copied().unwrap_or(none);
        let reach = Reach::of(at, self.mbs);
        let near = Near::find(
            [&above, &left, &self.corner],
            modes.reference,
            &self.h.sign_bias,
            &reach,
        );
        let way = bits.tree(&MOTION_TREE, &near.probs);
        modes.filter_mode = Some(match way {
            motion::ZERO => 1,
            motion::SPLIT => 3,
            _ => 2,
        });
        let mut mb = Neighbour {
            reference: modes.reference,
            ..none
        };
        if way == motion::SPLIT {
            let sixteen = self.split(bits, (&left, &above), near.best, &mut modes.mvs);
            modes.prediction = if sixteen {
                Prediction::Subblocks
            } else {
                Prediction::Quarters
            };
            let [_, _, _, r0, _, _, _, r1, _, _, _, r2, bottom @ ..] = modes.mvs;
            mb.split = true;
            mb.mv = bottom[3];
            mb.right = [r0, r1, r2, bottom[3]];
            mb.bottom = bottom;
        } else {
            let mv = match way {
                motion::NEAREST => near.nearest,
                motion::NEAR => near.near,
                motion::NEW => near.best.plus(Mv::read(bits, &self.h.probs.mv)),
                _ => Mv::default(),
            };
            modes.prediction = Prediction::Whole(mv);
            (mb.mv, mb.bottom, mb.right) = (mv, [mv; 4], [mv; 4]);
        }
        self.keep(at[0], mb);
    }

    /// Reads a split macroblock's vectors into `mvs` (16.4): whether each subblock has its own.
    fn split<B: Bits>(
        &self,
        bits: &mut B,
        (left, above): (&Neighbour, &Neighbour),
        best: Mv,
        mvs: &mut [Mv; 16],
    ) -> bool {
        let split = usize::from(bits.tree(&SPLIT_TREE, &SPLIT_PROBS));
        let Some((parts, count)) = SPLITS.get(split) else {
            return false;
        };
        for number in 0..*count {
            let first = parts.iter().position(|&p| p == number).unwrap_or(0);
            let at = |i: usize| mvs.get(i).copied().unwrap_or_default();
            let outside = |of: &[Mv; 4], i: usize| of.get(i).copied().unwrap_or_default();
            let beside = if first % 4 == 0 {
                outside(&left.right, first / 4)
            } else {
                at(first - 1)
            };
            let over = if first < 4 {
                outside(&above.bottom, first)
            } else {
                at(first - 4)
            };
            let mv = match bits.tree(&PART_TREE, part_probs(beside, over)) {
                part::LEFT => beside,
                part::ABOVE => over,
                part::ZERO => Mv::default(),
                _ => {
                    let mv = best.plus(Mv::read(bits, &self.h.probs.mv));
                    bits.about(What::Modes);
                    mv
                }
            };
            for (to, _) in mvs.iter_mut().zip(parts).filter(|(_, p)| **p == number) {
                *to = mv;
            }
        }
        *count == 16
    }
}

impl Default for Modes {
    fn default() -> Self {
        Self {
            segment: 0,
            skipped: false,
            reference: 0,
            prediction: Prediction::Intra {
                y: intra::DC,
                uv: intra::DC,
            },
            filter_mode: None,
            submodes: [0; 16],
            mvs: [Mv::default(); 16],
        }
    }
}
