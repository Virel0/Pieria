//! What decoding one picture (a frame, or one field) holds: where its bits are read, its
//! headers, the frame it fills and those it predicts from.

use pieria_headers::vc1::{Coding, PictureHeader, PictureType, Plane, Profile};

use crate::bits::Bits;
use crate::block::{Damaged, Escape};
use crate::field::FieldPic;
use crate::frame::{Frame, Lines};
use crate::overlap::Rows;
use crate::state::{Mb, Mv, Quant, State};
use crate::tables::Tables;

/// One picture being decoded.
pub(crate) struct Pic<'a> {
    pub(crate) bits: Bits<'a>,
    pub(crate) t: &'static Tables,
    pub(crate) c: &'a Coding,
    pub(crate) h: &'a PictureHeader,
    pub(crate) st: &'a mut State,
    /// The frame being filled, and which of its lines the picture covers.
    pub(crate) cur: &'a mut Frame,
    pub(crate) lines: Lines,
    /// Whether only luma is decoded: blocks 4 and 5 are read and left there, and the colour
    /// difference planes stay the mid-grey they start as.
    pub(crate) luma_only: bool,
    /// The anchor before the picture, and for a B picture the one after.
    pub(crate) fwd: Option<&'a Frame>,
    pub(crate) bwd: Option<&'a Frame>,
    /// The intra samples waiting for overlap smoothing.
    pub(crate) rows: &'a mut Rows,
    pub(crate) esc: Escape,
    /// The macroblock row the slice being decoded starts at.
    pub(crate) slice_top: usize,
    /// Whether the picture's intra blocks are overlap smoothed where they meet (clause 8.5).
    pub(crate) overlap: bool,
    /// The rounding control value, 0 or 1 (clause 8.3.7).
    pub(crate) rnd: i32,
    /// Macroblocks across and down the picture.
    pub(crate) mb_w: usize,
    pub(crate) mb_h: usize,
    /// The later anchor's vector for each macroblock, for a B picture's direct mode; empty
    /// where that anchor has none (an I picture or a skipped one).
    pub(crate) colocated: &'a [Mv],
    /// What an interlaced field picture holds besides.
    pub(crate) field: Option<FieldPic<'a>>,
}

impl Pic<'_> {
    /// Whether the stream is of the Advanced profile.
    #[inline]
    pub(crate) fn advanced(&self) -> bool {
        self.c.profile == Profile::Advanced
    }

    /// The picture's own quantizer: `PQUANT` with `HALFQP`.
    #[inline]
    pub(crate) fn picture_quant(&self) -> Quant {
        Quant {
            mquant: self.h.pquant,
            double: self.h.pquant * 2 + u8::from(self.h.halfqp),
        }
    }

    /// The alternative quantizer, `ALTPQUANT`.
    #[inline]
    fn alt_quant(&self) -> Quant {
        let q = self.h.dquant.alt_pquant.clamp(1, 31);
        Quant {
            mquant: q,
            double: q * 2,
        }
    }

    /// Whether macroblocks carry their quantizer themselves (`DQPROFILE` all macroblocks).
    #[inline]
    pub(crate) fn mquant_coded(&self) -> bool {
        self.h.dquant.in_frame && self.c.dquant == 1 && self.h.dquant.profile == 3
    }

    /// The quantizer of the macroblock at (`mbx`, `mby`), where it doesn't code one itself:
    /// `ALTPQUANT` on the edges `VOPDQUANT` names, `PQUANT` elsewhere (clause 7.1.1.31).
    pub(crate) fn edge_quant(&self, mbx: usize, mby: usize) -> Quant {
        let d = &self.h.dquant;
        if !d.in_frame {
            return self.picture_quant();
        }
        let (left, top) = (mbx == 0, mby == 0);
        let (right, bottom) = (mbx + 1 == self.mb_w, mby + 1 == self.mb_h);
        let edges = [left, top, right, bottom];
        let pick = |i: u8| edges.get(usize::from(i & 3)).copied().unwrap_or(false);
        let alt = match (self.c.dquant, d.profile) {
            (2, _) | (_, 0) => left || top || right || bottom,
            (_, 1) => pick(d.double_edge) || pick(d.double_edge + 1),
            (_, 2) => pick(d.single_edge),
            _ => false,
        };
        if alt {
            self.alt_quant()
        } else {
            self.picture_quant()
        }
    }

    /// Reads `MQDIFF` and `ABSMQ` (figure 29): the quantizer a macroblock codes.
    pub(crate) fn read_mquant(&mut self) -> Result<Quant, Damaged> {
        if self.h.dquant.bilevel {
            return Ok(if self.bits.bit() {
                self.alt_quant()
            } else {
                self.picture_quant()
            });
        }
        let diff = self.bits.read(3) as u8;
        let mquant = if diff == 7 {
            self.bits.read(5) as u8
        } else {
            self.h.pquant + diff
        };
        if !(1..=31).contains(&mquant) {
            return Err(Damaged);
        }
        Ok(Quant {
            mquant,
            double: mquant * 2,
        })
    }

    /// The quantizer of the macroblock at (`mbx`, `mby`), read where the macroblock codes it.
    pub(crate) fn mquant(&mut self, mbx: usize, mby: usize) -> Result<Quant, Damaged> {
        if self.mquant_coded() {
            self.read_mquant()
        } else {
            Ok(self.edge_quant(mbx, mby))
        }
    }

    /// The bit of `plane` for macroblock `index`, read from the macroblock layer where the
    /// plane is raw; false where the picture has no such plane.
    #[inline]
    pub(crate) fn plane_bit(&mut self, plane: Option<&Plane>, index: usize) -> bool {
        match plane {
            Some(Plane::Raw) => self.bits.bit(),
            Some(Plane::Bits(bits)) => bits.get(index).copied().unwrap_or(0) != 0,
            None => false,
        }
    }

    /// The macroblock at (`mbx`, `mby`), to fill in.
    #[inline]
    pub(crate) fn mb_mut(&mut self, mbx: usize, mby: usize) -> Option<&mut Mb> {
        self.st.mbs.get_mut(mby * self.mb_w + mbx)
    }

    /// Whether block `blk`'s samples are left out: a colour difference block's where only luma is
    /// decoded.
    #[inline]
    pub(crate) fn left_out(&self, blk: usize) -> bool {
        self.luma_only && blk > 3
    }

    /// Whether the picture is an I or BI picture.
    #[inline]
    pub(crate) fn intra_picture(&self) -> bool {
        matches!(self.h.kind, PictureType::I | PictureType::Bi)
    }

    /// Where the top left sample of block `blk` of the macroblock at (`mbx`, `mby`) lies in
    /// its plane, with the plane's number and the distance between the block's lines.
    #[inline]
    pub(crate) fn block_place(&self, mbx: usize, mby: usize, blk: usize) -> (usize, usize, usize) {
        let plane = blk.saturating_sub(3);
        let stride = self.cur.stride.get(plane).copied().unwrap_or(0);
        let (x, y) = match blk {
            0..=3 => (mbx * 16 + (blk & 1) * 8, mby * 16 + (blk >> 1) * 8),
            _ => (mbx * 8, mby * 8),
        };
        (
            plane,
            self.lines.at(y, stride) + x,
            stride * self.lines.step,
        )
    }
}
