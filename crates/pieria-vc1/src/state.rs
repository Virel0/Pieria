//! What decoding a picture keeps for each macroblock and block: the quantized coefficients
//! intra prediction reads (clause 8.1.3.2 and 8.1.3.7), the motion vectors prediction and
//! direct mode read, and what the loop filter needs to know of each block.

use crate::tables::small::Transform;

/// A quantizer in force for a macroblock (clause 8.1.3.8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Quant {
    /// `MQUANT`.
    pub(crate) mquant: u8,
    /// `double_quant`: `2 * MQUANT`, and `HALFQP` where the macroblock takes `PQUANT`.
    pub(crate) double: u8,
}

impl Quant {
    /// `DCStepSize` (clause 8.1.3.3).
    #[inline]
    pub(crate) fn dc_step(self) -> i32 {
        match self.mquant {
            0..=2 => 2 * i32::from(self.mquant),
            3 | 4 => 8,
            q => i32::from(q) / 2 + 6,
        }
    }
}

/// An intra block's quantized coefficients that later blocks predict from.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Pred {
    /// The quantized DC coefficient.
    pub(crate) dc: i16,
    /// The first row's seven AC coefficients.
    pub(crate) top: [i16; 7],
    /// The first column's seven AC coefficients.
    pub(crate) left: [i16; 7],
    /// The quantizer they were coded with.
    pub(crate) quant: Quant,
    /// Whether the block is intra, and so may be predicted from.
    pub(crate) intra: bool,
}

/// A motion vector in quarter samples, or none for an intra block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Mv {
    pub(crate) x: i16,
    pub(crate) y: i16,
    /// Whether the block is intra (its vector counts as zero).
    pub(crate) intra: bool,
    /// In a field picture, whether the vector refers to the field of opposite parity.
    pub(crate) opposite: bool,
}

/// How an interlaced frame picture's macroblock is motion compensated (clause 10.7.3.1). Its
/// four vectors are kept as: one vector four times; the four blocks' (top left, top right,
/// bottom left, bottom right); the top field's twice, then the bottom field's twice; or the
/// field blocks' (top left, top right, bottom left, bottom right).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum MvType {
    #[default]
    OneMv,
    FourFrame,
    TwoField,
    FourField,
}

impl MvType {
    /// Whether the vectors are field vectors.
    pub(crate) fn field(self) -> bool {
        matches!(self, Self::TwoField | Self::FourField)
    }
}

/// What the loop filter and later pictures need of one macroblock.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Mb {
    /// Bit `i` set: block `i` (0 to 3 luma, 4 Cb, 5 Cr) is intra.
    pub(crate) intra: u8,
    /// Each block's transform.
    pub(crate) transform: [Transform; 6],
    /// Each block's coded subblocks: bit 0 the top left 4 × 4, bit 1 top right, bit 2 bottom
    /// left, bit 3 bottom right. An 8 × 8 transform with coefficients sets all four.
    pub(crate) coded: [u8; 6],
    /// Whether the macroblock is skipped.
    pub(crate) skipped: bool,
    /// Whether the macroblock has four motion vectors.
    pub(crate) four_mv: bool,
    /// `OVERFLAGS`: whether its edges may be overlap smoothed (clause 8.5.2).
    pub(crate) overlap: bool,
    /// Whether it lies in the picture's decoded part (not lost to damage).
    pub(crate) decoded: bool,
    /// The macroblock row its slice starts at.
    pub(crate) slice: u16,
    /// The vector its colour difference blocks were predicted with.
    pub(crate) chroma_mv: (i16, i16),
    /// Field pictures: whether that vector refers to the field of opposite parity.
    pub(crate) chroma_opposite: bool,
    /// Interlaced frame pictures: how its vectors are laid out ([`MvType`]).
    pub(crate) mv_type: MvType,
    /// Interlaced frame pictures: whether its luma blocks hold alternate lines (`FIELDTX`).
    pub(crate) field_tx: bool,
}

impl Mb {
    /// Notes block `blk`'s transform and which of its quarters have coefficients.
    #[inline]
    pub(crate) fn set_block(&mut self, blk: usize, transform: Transform, quarters: u8) {
        if let (Some(t), Some(c)) = (self.transform.get_mut(blk), self.coded.get_mut(blk)) {
            *t = transform;
            *c = quarters;
        }
    }
}

/// The first of a pair, or with `second` the second.
#[inline]
pub(crate) fn of<T: Copy>(pair: &[T; 2], second: bool) -> T {
    let [a, b] = pair;
    if second { *b } else { *a }
}

/// The same, to change.
#[inline]
pub(crate) fn of_mut<T>(pair: &mut [T; 2], second: bool) -> &mut T {
    let [a, b] = pair;
    if second { b } else { a }
}

/// The arrays a picture's decoding fills, kept between pictures to save allocating.
#[derive(Debug, Default)]
pub(crate) struct State {
    /// Macroblocks across and down.
    pub(crate) mb_w: usize,
    pub(crate) mb_h: usize,
    /// Luma blocks' predictors, two to a macroblock each way.
    pub(crate) pred_y: Vec<Pred>,
    /// The colour difference blocks' predictors, one to a macroblock.
    pub(crate) pred_c: [Vec<Pred>; 2],
    /// Each luma block's forward motion vector.
    pub(crate) mv: Vec<Mv>,
    /// Each luma block's backward motion vector (B pictures).
    pub(crate) mv_back: Vec<Mv>,
    /// Each macroblock.
    pub(crate) mbs: Vec<Mb>,
    /// I pictures: whether each luma block is coded, for predicting `CBPCY`.
    pub(crate) coded_y: Vec<u8>,
}

impl State {
    /// Readies the arrays for a picture of `mb_w` by `mb_h` macroblocks, cleared.
    pub(crate) fn reset(&mut self, mb_w: usize, mb_h: usize) {
        self.mb_w = mb_w;
        self.mb_h = mb_h;
        let mbs = mb_w * mb_h;
        let fill = |v: &mut Vec<Pred>, n: usize| {
            v.clear();
            v.resize(n, Pred::default());
        };
        fill(&mut self.pred_y, mbs * 4);
        fill(&mut self.pred_c[0], mbs);
        fill(&mut self.pred_c[1], mbs);
        self.mv.clear();
        self.mv.resize(mbs * 4, Mv::default());
        self.mv_back.clear();
        self.mv_back.resize(mbs * 4, Mv::default());
        self.mbs.clear();
        self.mbs.resize(mbs, Mb::default());
        self.coded_y.clear();
        self.coded_y.resize(mbs * 4, 0);
    }

    /// The predictor grid of block `blk` of a macroblock (0 to 3 luma, 4 Cb, 5 Cr), with the
    /// grid's width and the block's place in it for the macroblock at (`mbx`, `mby`).
    #[inline]
    pub(crate) fn pred_place(&self, mbx: usize, mby: usize, blk: usize) -> (usize, usize, usize) {
        match blk {
            0..=3 => (self.mb_w * 2, mbx * 2 + (blk & 1), mby * 2 + (blk >> 1)),
            _ => (self.mb_w, mbx, mby),
        }
    }

    /// The predictor grid block `blk` belongs to.
    #[inline]
    pub(crate) fn preds(&self, blk: usize) -> &[Pred] {
        match blk {
            0..=3 => &self.pred_y,
            4 => &self.pred_c[0],
            _ => &self.pred_c[1],
        }
    }

    /// The same, to write.
    #[inline]
    pub(crate) fn preds_mut(&mut self, blk: usize) -> &mut [Pred] {
        match blk {
            0..=3 => &mut self.pred_y,
            4 => &mut self.pred_c[0],
            _ => &mut self.pred_c[1],
        }
    }
}
