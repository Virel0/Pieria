//! The macroblock layer (ITU-T H.264, 7.3.5 and 7.4.5), shared by CAVLC and CABAC: each reads
//! the syntax elements through [`Entropy`], and this puts them together, works out what they
//! leave to derive (intra modes, motion vectors), and has the macroblock reconstructed.

use crate::error::Corrupt;
use crate::mbtype::{self, MbType};
use crate::picture::{Current, DC_MODES, Kind, Layout, MbInfo, block_xy};
use crate::recon::{self, Coeffs};
use crate::sample::Sample;
use crate::slice::{Left, Slice, SliceKind};
use crate::transform::Scale;
use crate::{inter, residual};

/// Which block of a macroblock a residual block is, and its `ctxBlockCat` (table 9-42).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Block {
    /// Intra_16x16's luma DC (category 0).
    LumaDc,
    /// Intra_16x16's luma AC of a 4x4 block, by `luma4x4BlkIdx` (category 1).
    LumaAc(u8),
    /// A 4x4 luma block (category 2).
    Luma4x4(u8),
    /// An 8x8 luma block, by `luma8x8BlkIdx` (category 5).
    Luma8x8(u8),
    /// A chroma component's DC, 0 for Cb and 1 for Cr (category 3).
    ChromaDc(u8),
    /// A chroma component's AC of a 4x4 block, by `chroma4x4BlkIdx` (category 4).
    ChromaAc(u8, u8),
}

/// Where a macroblock is, for the contexts its syntax elements are read in.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Here {
    /// `CurrMbAddr`.
    pub(crate) mb: usize,
    /// The slice's number in the picture.
    pub(crate) slice: u32,
    /// Whether the macroblock is intra, which some CABAC contexts of unavailable neighbours
    /// depend on.
    pub(crate) intra: bool,
    /// Where its first 4x4 block is in the picture's grid, column and row: worked out once a
    /// macroblock, as it takes a division, for the blocks that ask where they are.
    pub(crate) first: (usize, usize),
}

impl Here {
    /// Where 4x4 block `blk` of the macroblock lies in the picture's 4x4 grid, as (x, y):
    /// [`block_xy`]'s answer.
    pub(crate) fn block(&self, blk: usize) -> (usize, usize) {
        let (bx, by) = crate::tables::BLOCK_XY.get(blk).copied().unwrap_or((0, 0));
        (
            self.first.0 + usize::from(bx),
            self.first.1 + usize::from(by),
        )
    }
}

/// Where a residual block's levels go: the one coded `i`-th into `out` at the raster place
/// `scan[i]` gives, scaled there by `scale` (8.5.12.1, 8.5.13.1) where it is given (DC blocks
/// are scaled after their transform).
pub(crate) struct Levels<'a, S = u8> {
    pub(crate) out: &'a mut [i32],
    pub(crate) scan: &'a [u8],
    pub(crate) scale: Option<Scale<'a, S>>,
}

impl<S: Sample> Levels<'_, S> {
    /// Puts the level coded `i`-th.
    #[inline(always)]
    pub(crate) fn put(&mut self, i: usize, level: i32) {
        let Some(p) = self.scan.get(i).map(|&p| usize::from(p)) else {
            return;
        };
        if let Some(c) = self.out.get_mut(p) {
            *c = match &self.scale {
                Some(s) => s.apply(level, p),
                None => level,
            };
        }
    }
}

impl<S: Sample> Levels<'_, S> {
    /// Puts the levels `levels`, each coded at the place of `places` beside it: [`Levels::put`]
    /// for each, with whether they are scaled asked once for them all.
    #[inline(always)]
    pub(crate) fn put_all(&mut self, places: &[u8], levels: &[i32]) {
        let each = places.iter().zip(levels);
        match &self.scale {
            Some(scale) => {
                for (&i, &level) in each {
                    let Some(&p) = self.scan.get(usize::from(i)) else {
                        continue;
                    };
                    if let Some(c) = self.out.get_mut(usize::from(p)) {
                        *c = scale.apply(level, usize::from(p));
                    }
                }
            }
            None => {
                for (&i, &level) in each {
                    let Some(&p) = self.scan.get(usize::from(i)) else {
                        continue;
                    };
                    if let Some(c) = self.out.get_mut(usize::from(p)) {
                        *c = level;
                    }
                }
            }
        }
    }
}

/// The syntax elements of a macroblock, as CAVLC (9.2) or CABAC (9.3) read them.
pub(crate) trait Entropy {
    /// How the picture's macroblocks lie, which the lookups of neighbours follow.
    type L: Layout;
    /// `mb_type`, numbered as the slice's type numbers it.
    fn mb_type(&mut self, s: &Slice<'_>, pic: &Current, at: Here) -> Result<u32, Corrupt>;
    /// `sub_mb_type`.
    fn sub_mb_type(&mut self, s: &Slice<'_>) -> Result<u32, Corrupt>;
    /// `transform_size_8x8_flag`.
    fn transform_8x8(&mut self, pic: &Current, at: Here) -> Result<bool, Corrupt>;
    /// `prev_intra4x4_pred_mode_flag` (or 8x8's) and, if clear, `rem_intra4x4_pred_mode`:
    /// None to take the predicted mode.
    fn intra_mode(&mut self) -> Result<Option<u8>, Corrupt>;
    /// `intra_chroma_pred_mode`.
    fn chroma_mode(&mut self, pic: &Current, at: Here) -> Result<u8, Corrupt>;
    /// `ref_idx_lX` of the partition whose top-left 4x4 block is `block`: (x, y) in the
    /// picture's grid, and its `luma4x4BlkIdx` in the macroblock. It is below `count`.
    fn ref_idx(
        &mut self,
        pic: &Current,
        at: Here,
        list: usize,
        block: (usize, usize, u8),
        count: u32,
    ) -> Result<u32, Corrupt>;
    /// `mvd_lX` of that partition.
    fn mvd(
        &mut self,
        pic: &Current,
        at: Here,
        list: usize,
        block: (usize, usize, u8),
    ) -> Result<[i32; 2], Corrupt>;
    /// `coded_block_pattern`.
    fn cbp(&mut self, pic: &Current, at: Here, intra: bool) -> Result<u8, Corrupt>;
    /// `mb_qp_delta`.
    fn qp_delta(&mut self) -> Result<i32, Corrupt>;
    /// One residual block of at most `max` coefficients into `out`, only nonzero ones written.
    /// Gives its count of coefficients for CAVLC, or its `coded_block_flag` for CABAC.
    fn residual(
        &mut self,
        pic: &Current,
        at: Here,
        block: Block,
        out: Levels<'_, <Self::L as Layout>::S>,
        max: usize,
    ) -> Result<u8, Corrupt>;
    /// Starts the residual of the macroblock at `at`, whose counts are at `place` in the
    /// picture's grids and are all 0 there, with its coded block pattern `cbp`, Intra_16x16 if
    /// `i16`: a reader that keeps the counts around a macroblock itself gathers them here.
    #[inline(always)]
    fn begin(&mut self, _pic: &Current, _at: Here, _place: residual::Place, _coded: (u8, bool)) {}
    /// Notes the count `n` of 4x4 luma block `blk` of the macroblock at `place` for the blocks
    /// after it: in the picture's grid, unless the reader keeps the macroblock's counts itself.
    #[inline(always)]
    fn counted(&mut self, pic: &mut Current, place: residual::Place, blk: usize, n: u8) {
        residual::set_count(pic, place, blk, n);
    }
    /// [`Entropy::counted`] for chroma AC block `blk` of component `comp`.
    #[inline(always)]
    fn chroma_counted(
        &mut self,
        pic: &mut Current,
        place: residual::Place,
        (comp, blk): (usize, usize),
        n: u8,
    ) {
        residual::set_chroma_count(pic, place, comp, blk, n);
    }
    /// Ends the residual [`Entropy::begin`] started, read or broken off: a reader that kept
    /// the macroblock's counts itself writes them to the picture's grids.
    #[inline(always)]
    fn end(&mut self, _pic: &mut Current) {}
    /// An I_PCM macroblock's 384 samples.
    fn pcm(&mut self, samples: &mut [<Self::L as Layout>::S; 384]) -> Result<(), Corrupt>;
    /// Says that the macroblock coded no `mb_qp_delta` (CABAC's context for the next one).
    fn no_qp_delta(&mut self) {}
    /// Whether this is CABAC, which codes an 8x8 block's coefficients as one block.
    fn cabac(&self) -> bool;
}

/// Reads macroblock `mb`, which isn't skipped, its coefficients into `coeffs`, and gives what
/// is left to do for it: its reconstruction ([`recon::macroblock`]) with the slice's `QPY` as
/// it stands now, or nothing for I_PCM, whose samples are written.
pub(crate) fn read<E: Entropy>(
    e: &mut E,
    s: &mut Slice<'_>,
    pic: &mut Current,
    coeffs: &mut Coeffs,
    mb: usize,
) -> Result<Left, Corrupt> {
    pic.enter(mb);
    let mut at = Here {
        mb,
        slice: s.num,
        intra: false,
        first: pic.first_block(mb),
    };
    let t = e.mb_type(s, pic, at)?;
    let ty = match s.kind {
        SliceKind::I => mbtype::intra(t),
        SliceKind::P => mbtype::p(t),
        SliceKind::B => mbtype::b(t),
    }
    .ok_or(Corrupt)?;
    at.intra = ty.intra();
    let info = s.info(kind(ty));
    if let Some(m) = pic.mbs.get_mut(mb) {
        *m = info;
    }
    if ty == MbType::Pcm {
        pcm(e, s, pic, mb)?;
        return Ok(Left::Nothing);
    }
    let mut t8 = false;
    let mut chroma_mode = 0;
    // How an inter macroblock is split, where its motion's making told.
    let mut shape = None;
    let mut cbp = match ty {
        MbType::I16x16 { cbp, .. } => cbp,
        _ => 0,
    };
    if ty.intra() {
        if ty == MbType::INxN {
            t8 = s.transform_8x8_mode && e.transform_8x8(pic, at)?;
            intra_modes(e, s, pic, at, t8)?;
        } else {
            pic.dc_modes(mb);
        }
        chroma_mode = e.chroma_mode(pic, at)?;
        if chroma_mode > 3 {
            return Err(Corrupt);
        }
        inter::no_motion(pic, mb);
    } else {
        pic.dc_modes(mb);
        let (small, known) = inter::prediction(e, s, pic, at, ty)?;
        shape = known;
        cbp = e.cbp(pic, at, false)?;
        t8 = cbp & 15 != 0
            && s.transform_8x8_mode
            && !small
            && (ty != MbType::Direct || s.direct_8x8_inference)
            && e.transform_8x8(pic, at)?;
    }
    if ty == MbType::INxN {
        cbp = e.cbp(pic, at, true)?;
    }
    if let Some(m) = pic.mbs.get_mut(mb) {
        m.cbp = cbp;
        m.transform_8x8 = t8;
        m.chroma_mode = chroma_mode;
    }
    let i16 = matches!(ty, MbType::I16x16 { .. });
    if cbp != 0 || i16 {
        let delta = e.qp_delta()?;
        s.qp = next_qp::<<E::L as Layout>::S>(s.qp, delta)?;
        let read = residual::read(e, (s, pic), at, (cbp, i16, t8), coeffs);
        e.end(pic);
        read?;
    } else {
        e.no_qp_delta();
        residual::none(pic, mb);
    }
    let qp = i8::try_from(s.qp).unwrap_or(0);
    if let Some(m) = pic.mbs.get_mut(mb) {
        m.qp = qp;
        m.nonzero = coeffs.nonzero();
        m.dc_coded = u8::from(coeffs.dc_coded) | coeffs.chroma_dc_coded << 1;
    }
    Ok(Left::Coded(ty, shape))
}

/// `QPY` of a macroblock with `mb_qp_delta` `delta` after one with `QPY` `qp` (7.4.5): it goes
/// round from its largest, 51, to its least, `-QpBdOffsetY`.
#[inline(always)]
fn next_qp<S: Sample>(qp: i32, delta: i32) -> Result<i32, Corrupt> {
    let below = S::QP_BD_OFFSET;
    if !(-(26 + below / 2)..=25 + below / 2).contains(&delta) {
        return Err(Corrupt);
    }
    Ok((qp + delta + 52 + 2 * below) % (52 + below) - below)
}

/// The kind the neighbours see of a macroblock of type `ty`.
fn kind(ty: MbType) -> Kind {
    match ty {
        MbType::INxN => Kind::I4x4,
        MbType::I16x16 { .. } => Kind::I16x16,
        MbType::Pcm => Kind::Pcm,
        MbType::Direct => Kind::BDirect,
        _ => Kind::Inter,
    }
}

/// Reads an I_NxN macroblock's prediction modes and works each out from its neighbours'
/// (8.3.1.1 and 8.3.2.1).
fn intra_modes<E: Entropy>(
    e: &mut E,
    s: &Slice<'_>,
    pic: &mut Current,
    at: Here,
    t8: bool,
) -> Result<(), Corrupt> {
    let mb = at.mb;
    if t8 && let Some(m) = pic.mbs.get_mut(mb) {
        m.kind = Kind::I8x8;
    }
    pic.not_bare(mb, DC_MODES);
    let (count, step) = if t8 { (4, 4) } else { (16, 1) };
    for i in 0..count {
        let blk = i * step;
        let (x, y) = at.block(blk);
        debug_assert_eq!((x, y), block_xy(pic.mbs_x, mb, blk));
        let predicted = predicted_mode::<E::L>(s.constrained_intra, pic, at, (x, y), blk as u8);
        let mode = match e.intra_mode()? {
            None => predicted,
            Some(rem) if rem < predicted => rem,
            Some(rem) => rem + 1,
        };
        let size = if t8 { 2 } else { 1 };
        for dy in 0..size {
            for dx in 0..size {
                let i = (y + dy) * pic.w4() + x + dx;
                if let Some(m) = pic.modes.get_mut(i) {
                    *m = mode;
                }
            }
        }
    }
    Ok(())
}

/// The predicted intra mode of the block at (`x`, `y`) in the picture's grid, in the
/// macroblock at `at`: the lesser of the modes left of it and above it, or DC where either
/// isn't there or is inter under constrained intra prediction. A neighbour inside the
/// macroblock comes before the block (6.4.11.4) and is intra, so its mode is read from the
/// grid next to the block's; one outside is found from the macroblock's side
/// ([`Current::left_of`], [`Current::above`]).
fn predicted_mode<L: Layout>(
    constrained: bool,
    pic: &Current,
    at: Here,
    (x, y): (usize, usize),
    blk: u8,
) -> u8 {
    let w4 = pic.w4();
    let near = |back: usize| {
        (y * w4 + x)
            .checked_sub(back)
            .and_then(|i| pic.modes.get(i))
    };
    let across = |found: Option<usize>| {
        let i = found?;
        // The macroblock holding a block of the grid: four blocks across and down each.
        let n = (i / w4.max(1) / 4) * pic.mbs_x + (i % w4.max(1)) / 4;
        if constrained && !pic.mb(n).kind.intra() {
            return None;
        }
        pic.modes.get(i)
    };
    let left = if x % 4 != 0 {
        near(1)
    } else {
        across(pic.left_of::<L>(at, y % 4))
    };
    let above = if y % 4 != 0 {
        near(w4)
    } else {
        across(pic.above::<L>(at, x % 4))
    };
    let searched = |nx, ny| {
        let (n, i) = pic.block::<L>(nx, ny, at.mb, blk, at.slice)?;
        if constrained && !pic.mb(n).kind.intra() && n != at.mb {
            return None;
        }
        pic.modes.get(i)
    };
    debug_assert_eq!(
        (left, above),
        (
            searched(x as isize - 1, y as isize),
            searched(x as isize, y as isize - 1)
        ),
        "block {blk}'s neighbours read from the grid and searched for"
    );
    match (left, above) {
        (Some(&a), Some(&b)) => a.min(b),
        _ => 2,
    }
}

/// An I_PCM macroblock: its samples as they are, and its neighbours told it's all coded.
fn pcm<E: Entropy>(e: &mut E, s: &Slice<'_>, pic: &mut Current, mb: usize) -> Result<(), Corrupt> {
    let mut samples = [<E::L as Layout>::S::default(); 384];
    e.pcm(&mut samples)?;
    e.no_qp_delta();
    recon::pcm::<E::L>(pic, mb, &samples);
    pic.dc_modes(mb);
    inter::no_motion(pic, mb);
    residual::all_coded(pic, mb);
    if let Some(m) = pic.mbs.get_mut(mb) {
        *m = MbInfo {
            cbp: 0x2F,
            qp: i8::try_from(s.qp).unwrap_or(0),
            dc_coded: 7,
            nonzero: 0xFFFF,
            ..*m
        };
    }
    Ok(())
}

#[cfg(test)]
mod tests;
