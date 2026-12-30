//! A slice being decoded: what its header and parameter sets fix for its macroblocks
//! ([`Slice`]), and its slice data (ITU-T H.264, 7.3.4): the macroblocks in order, skipped
//! ones among them, read with CAVLC or CABAC.

use pieria_headers::h264::Structure;

use crate::bits::Bits;
use crate::cabac::Cabac;
use crate::cavlc::mb::Cavlc;
use crate::error::Corrupt;
use crate::inter;
use crate::layer;
use crate::mbtype::Shape;
use crate::picture::{Current, Kind, Layout, MbInfo, Raster};
use crate::rows::Rows;
use crate::sample::Kept;
use crate::store::{Stored, View, key};
use crate::transform::LevelScales;
use crate::weights::{Settled, Weights};

/// What a slice is coded as, of the types decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SliceKind {
    I,
    P,
    B,
}

/// A reference picture as a slice's list names it: a frame, or a field of one.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RefPic<'a> {
    pub(crate) frame: &'a Stored,
    /// The frame or which of its fields.
    pub(crate) structure: Structure,
    /// Its `PicOrderCnt()`.
    pub(crate) poc: i32,
    pub(crate) long_term: bool,
}

impl RefPic<'_> {
    /// The number telling it from other reference pictures ([`key`]).
    pub(crate) fn key(&self) -> i32 {
        key(self.frame.id, self.structure)
    }

    /// Its samples.
    pub(crate) fn view(&self) -> View<'_> {
        self.frame.view(self.structure)
    }

    /// The field's parity, true for the bottom one; None for a frame.
    pub(crate) fn parity(&self) -> Option<bool> {
        parity(self.structure)
    }
}

/// A picture structure's parity, true for the bottom field; None for a frame.
pub(crate) fn parity(structure: Structure) -> Option<bool> {
    match structure {
        Structure::Frame => None,
        Structure::Top => Some(false),
        Structure::Bottom => Some(true),
    }
}

/// What the macroblocks of a slice share.
#[derive(Debug)]
pub(crate) struct Slice<'a> {
    pub(crate) kind: SliceKind,
    /// The slice's number in its picture, from 1.
    pub(crate) num: u32,
    /// `QPY` as it stands: `SliceQPY`, then each macroblock's.
    pub(crate) qp: i32,
    /// `SliceQPY`, which CABAC's contexts start from.
    pub(crate) slice_qp: i32,
    pub(crate) cabac_init_idc: u8,
    pub(crate) constrained_intra: bool,
    pub(crate) transform_8x8_mode: bool,
    pub(crate) direct_8x8_inference: bool,
    pub(crate) direct_spatial: bool,
    pub(crate) chroma_offsets: [i8; 2],
    /// `disable_deblocking_filter_idc` and `FilterOffsetA` and `FilterOffsetB`.
    pub(crate) filter: (u8, i8, i8),
    pub(crate) scales: &'a LevelScales,
    /// `RefPicList0` and `RefPicList1`, as long as the slice's active references.
    pub(crate) refs: [Vec<RefPic<'a>>; 2],
    pub(crate) weights: Weights,
    /// What the weights come to, by reference ([`Settled`]).
    pub(crate) settled: Settled,
    /// The picture's `PicOrderCnt()`.
    pub(crate) poc: i32,
    /// The picture's `TopFieldOrderCnt` and `BottomFieldOrderCnt`, the same in a field.
    pub(crate) pocs: [i32; 2],
    /// Whether the picture is a frame or a field.
    pub(crate) structure: Structure,
    /// In an MBAFF frame, the parity of the macroblock being decoded if it is a field
    /// macroblock (true for the bottom one); None for a frame macroblock and elsewhere.
    pub(crate) mb_parity: Option<bool>,
}

impl Slice<'_> {
    /// What a macroblock of kind `kind` in this slice leaves for its neighbours, before its
    /// syntax says more.
    pub(crate) fn info(&self, kind: Kind) -> MbInfo {
        MbInfo {
            slice: self.num,
            kind,
            qp: i8::try_from(self.qp).unwrap_or(0),
            filter: self.filter,
            chroma_offsets: self.chroma_offsets,
            field: self.structure != Structure::Frame || self.mb_parity.is_some(),
            ..MbInfo::default()
        }
    }

    /// The number of the picture reference `index` of list `list` names ([`RefPic::key`]), of the
    /// macroblock being decoded: −1 where the list hasn't it.
    #[inline]
    pub(crate) fn key(&self, list: usize, index: i8) -> i32 {
        if self.mb_parity.is_some() {
            return self.reference(list, index).map_or(-1, |r| r.key());
        }
        let named = || self.refs.get(list)?.get(usize::try_from(index).ok()?);
        named().map_or(-1, RefPic::key)
    }

    /// Reference `index` of list `list` of the macroblock being decoded, if the list has it:
    /// for a field macroblock of an MBAFF frame, the field of entry `index / 2` of the same
    /// parity as the macroblock, or of the other where `index` is odd (8.4.2.1).
    pub(crate) fn reference(&self, list: usize, index: i8) -> Option<RefPic<'_>> {
        let index = usize::try_from(index).ok()?;
        let Some(parity) = self.mb_parity else {
            return self.refs.get(list)?.get(index).copied();
        };
        let entry = self.refs.get(list)?.get(index / 2)?;
        let structure = if (index % 2 == 1) != parity {
            Structure::Bottom
        } else {
            Structure::Top
        };
        Some(RefPic {
            structure,
            poc: entry.frame.poc(structure),
            ..*entry
        })
    }

    /// How many references list `list` of the macroblock being decoded has: twice the
    /// slice's for a field macroblock of an MBAFF frame.
    pub(crate) fn count(&self, list: usize) -> usize {
        let n = self.refs.get(list).map_or(0, Vec::len);
        if self.mb_parity.is_some() { 2 * n } else { n }
    }

    /// `PicOrderCnt()` of the current picture as the macroblock being decoded sees it: of its
    /// field of the macroblock's parity, for a field macroblock of an MBAFF frame.
    pub(crate) fn mb_poc(&self) -> i32 {
        match self.mb_parity {
            Some(bottom) => self
                .pocs
                .get(usize::from(bottom))
                .copied()
                .unwrap_or(self.poc),
            None => self.poc,
        }
    }
}

/// Takes back a macroblock whose syntax broke off, to be concealed with the others no slice
/// decoded.
fn forget(pic: &mut Current, mb: usize) {
    if let Some(m) = pic.mbs.get_mut(mb) {
        *m = MbInfo::default();
    }
}

/// Works out the motion of a skipped macroblock, P_Skip or B_Skip (7.4.4), and gives how it
/// is split where that is known, for its prediction ([`inter::predict`]).
fn skip_motion<L: Layout>(s: &Slice<'_>, pic: &mut Current, mb: usize) -> Option<Shape> {
    let kind = if s.kind == SliceKind::B {
        Kind::BSkip
    } else {
        Kind::PSkip
    };
    if let Some(m) = pic.mbs.get_mut(mb) {
        *m = s.info(kind);
    }
    pic.enter(mb);
    let one = inter::skipped::<L>(s, pic, mb);
    pic.set_bare(mb);
    // P_Skip is one partition, and B_Skip where direct prediction gave it one motion.
    one.then_some(Shape::Whole)
}

/// Decodes a skipped macroblock: its motion, then its prediction.
fn skipped<L: Layout>(s: &Slice<'_>, pic: &mut Current, mb: usize) {
    let shape = skip_motion::<L>(s, pic, mb);
    inter::predict::<L::S>(s, pic, mb, shape);
}

/// Whether macroblock `mb`, the one being decoded, is the last of its row.
fn ends_row(pic: &Current, mb: usize) -> bool {
    pic.column_row(mb).0 + 1 >= pic.mbs_x
}

mod batch;
mod pairs;

pub(crate) use batch::{Batch, Left};

/// Decodes the slice data of a CAVLC slice from `bits`, starting at macroblock `first`. Gives
/// how many macroblocks it decoded before it ended or broke off. A slice reaching a macroblock
/// an earlier slice of the picture decoded breaks off there, leaving it as it was: its row may
/// already be filtered and handed to other pictures.
pub(crate) fn cavlc<S: Kept>(
    s: &mut Slice<'_>,
    pic: &mut Current,
    batch: &mut Batch,
    bits: Bits<'_>,
    (first, rows): (usize, &mut Rows<'_>),
) -> (usize, Result<(), Corrupt>) {
    if pic.mbaff {
        return pairs::cavlc::<S>(s, pic, batch, bits, (first, rows));
    }
    let total = pic.mbs.len();
    let mut e = Cavlc::<Raster<S>>::new(bits, s.kind);
    let mut mb = first;
    let result = (|| {
        loop {
            if s.kind != SliceKind::I {
                let run = e.bits.ue() as usize;
                if run > total.saturating_sub(mb) {
                    return Err(Corrupt);
                }
                for _ in 0..run {
                    if rows.taken(mb) {
                        return Err(Corrupt);
                    }
                    let shape = skip_motion::<Raster<S>>(s, pic, mb);
                    if batch.push(mb, s.qp, Left::Skipped(shape)) || ends_row(pic, mb) {
                        batch.run::<S>(s, pic, rows, false);
                    }
                    mb += 1;
                }
                if run > 0 && !e.bits.more_data() {
                    return Ok(());
                }
            }
            if mb >= total || rows.taken(mb) {
                return Err(Corrupt);
            }
            let coeffs = batch.coeffs().ok_or(Corrupt)?;
            let left = match layer::read(&mut e, s, pic, coeffs, mb) {
                Ok(left) => left,
                Err(c) => {
                    forget(pic, mb);
                    return Err(c);
                }
            };
            let full = batch.push(mb, s.qp, left);
            mb += 1;
            if e.bits.overrun() {
                // The macroblock read past the slice's data: what it read there isn't its own.
                batch.run::<S>(s, pic, rows, true);
                forget(pic, mb - 1);
                return Err(Corrupt);
            }
            if full || ends_row(pic, mb - 1) {
                batch.run::<S>(s, pic, rows, false);
            }
            if !e.bits.more_data() {
                return Ok(());
            }
        }
    })();
    batch.run::<S>(s, pic, rows, false);
    (mb - first, result)
}

/// Decodes the slice data of a CABAC slice from `bits`, starting at macroblock `first`, as
/// [`cavlc`] does.
pub(crate) fn cabac<S: Kept>(
    s: &mut Slice<'_>,
    pic: &mut Current,
    batch: &mut Batch,
    mut bits: Bits<'_>,
    (first, rows): (usize, &mut Rows<'_>),
) -> (usize, Result<(), Corrupt>) {
    if pic.mbaff {
        return pairs::cabac::<S>(s, pic, batch, bits, (first, rows));
    }
    let total = pic.mbs.len();
    bits.align();
    let mut mb = first;
    let Ok(mut e) = Cabac::<Raster<S>>::new(bits, s) else {
        return (0, Err(Corrupt));
    };
    let result = (|| {
        loop {
            if mb >= total || rows.taken(mb) {
                return Err(Corrupt);
            }
            pic.enter(mb);
            let left = if s.kind != SliceKind::I && e.skip_flag(s, pic, mb)? {
                let shape = skip_motion::<Raster<S>>(s, pic, mb);
                e.no_qp_delta_skip();
                Left::Skipped(shape)
            } else {
                let coeffs = batch.coeffs().ok_or(Corrupt)?;
                match layer::read(&mut e, s, pic, coeffs, mb) {
                    Ok(left) => left,
                    Err(c) => {
                        forget(pic, mb);
                        return Err(c);
                    }
                }
            };
            let full = batch.push(mb, s.qp, left);
            mb += 1;
            if e.overrun() {
                // The macroblock read past the slice's data: what it read there isn't its own,
                // nor is an end_of_slice_flag read from there.
                batch.run::<S>(s, pic, rows, true);
                forget(pic, mb - 1);
                return Err(Corrupt);
            }
            if full || ends_row(pic, mb - 1) {
                batch.run::<S>(s, pic, rows, false);
            }
            if e.end_of_slice()? {
                return Ok(());
            }
            if e.overrun() {
                // The flag read past the data: the slice breaks off before another macroblock.
                return Err(Corrupt);
            }
        }
    })();
    batch.run::<S>(s, pic, rows, false);
    (mb - first, result)
}
