//! The macroblock layer of progressive P pictures (clause 8.3.5, table 29).

use pieria_headers::vc1::MvMode;

use crate::block::Damaged;
use crate::inter::{ADVANCED, Coded, INTERLACE, SIMPLE_MAIN, Scans};
use crate::intra::Rule;
use crate::mv::{MvData, chroma_mv, median3, median4, read_mv_data, smod};
use crate::pic::Pic;
use crate::predict::Planes;
use crate::simd;
use crate::state::{Mv, Quant, State};
use crate::transform::Block;

impl Pic<'_> {
    /// The scans of the picture's inter blocks, and of its intra blocks.
    #[inline]
    pub(crate) fn scans(&self) -> &'static Scans {
        if self.field.is_some() {
            &INTERLACE
        } else if self.advanced() {
            &ADVANCED
        } else {
            &SIMPLE_MAIN
        }
    }

    /// Reads `MVDATA` or `BLKMVDATA`.
    #[inline]
    pub(crate) fn mv_data(&mut self) -> Result<MvData, Damaged> {
        let table = self.t.mv_diff.get(usize::from(self.h.mvtab & 3));
        let halfpel = self.halfpel();
        read_mv_data(
            &mut self.bits,
            table.ok_or(Damaged)?,
            self.h.mvrange,
            halfpel,
        )
    }

    /// The vector a differential and its predictor give (clause 8.3.5.4.1).
    #[inline]
    pub(crate) fn add_mv(&self, d: &MvData, pred: (i32, i32)) -> Mv {
        let (rx, ry) = self.mv_range();
        Mv {
            x: smod(d.dx + pred.0, rx) as i16,
            y: smod(d.dy + pred.1, ry) as i16,
            ..Mv::default()
        }
    }

    /// Decodes the macroblock at (`mbx`, `mby`) of a progressive P picture.
    pub(crate) fn p_mb(&mut self, mbx: usize, mby: usize) -> Result<(), Damaged> {
        let index = mby * self.mb_w + mbx;
        let h = self.h;
        let four =
            self.mv_mode() == MvMode::Mixed && self.plane_bit(h.planes.mvtypemb.as_ref(), index);
        let skipped = self.plane_bit(h.planes.skipmb.as_ref(), index);
        let slice = self.slice_top as u16;
        if let Some(mb) = self.mb_mut(mbx, mby) {
            mb.decoded = true;
            mb.skipped = skipped;
            mb.four_mv = four;
            mb.slice = slice;
            mb.overlap = true;
        }
        if four {
            self.p_four_mv(mbx, mby, skipped)
        } else {
            self.p_one_mv(mbx, mby, skipped)
        }
    }

    /// A 1-MV macroblock.
    fn p_one_mv(&mut self, mbx: usize, mby: usize, skipped: bool) -> Result<(), Damaged> {
        let at = (mbx, mby);
        let data = if skipped {
            MvData::default()
        } else {
            self.mv_data()?
        };
        if data.intra {
            let intra = Mv {
                intra: true,
                ..Mv::default()
            };
            Self::store_mv(&mut self.st.mv, self.mb_w, at, 0, true, intra);
            return self.p_intra_mb(mbx, mby, data.more);
        }
        let (pre, ac) = self.predict_mv(&self.st.mv, at, 0, true);
        let pred = self.hybrid(pre, ac);
        let mv = self.add_mv(&data, pred);
        Self::store_mv(&mut self.st.mv, self.mb_w, at, 0, true, mv);
        let mut cbp = 0;
        let mut q = self.edge_quant(mbx, mby);
        if data.more {
            cbp = self.read_cbp()?;
            if self.mquant_coded() {
                q = self.read_mquant()?;
            }
        }
        let v = (i32::from(mv.x), i32::from(mv.y));
        let (motion, bicubic) = (self.motion(), self.bicubic());
        let mut out = Planes::of(self.cur, self.lines, at);
        let c = chroma_mv(v.0, v.1, self.c.fast_uv_mc);
        if let Some(fwd) = self.fwd {
            motion.luma(fwd, at, (0, 0), v, (16, 16), bicubic, &mut out);
            motion.chroma(fwd, at, motion.pull_back_chroma(c, at), &mut out);
        }
        if let Some(mb) = self.mb_mut(mbx, mby) {
            mb.chroma_mv = (c.0 as i16, c.1 as i16);
        }
        self.inter_blocks(at, cbp, q, data.more)
    }

    /// Whether a P picture's luma is predicted with the bicubic filter.
    #[inline]
    fn bicubic(&self) -> bool {
        self.mv_mode() != MvMode::HalfPelBilinear
    }

    /// Reads `CBPCY` of a P or B picture.
    #[inline]
    pub(crate) fn read_cbp(&mut self) -> Result<u32, Damaged> {
        let table = self.t.cbpcy_p.get(usize::from(self.h.cbptab & 3));
        table.ok_or(Damaged)?.read(&mut self.bits).ok_or(Damaged)
    }

    /// Decodes the coded blocks of an inter macroblock (those of `cbp`) and adds them to its
    /// prediction, which the frame holds.
    pub(crate) fn inter_blocks(
        &mut self,
        at: (usize, usize),
        cbp: u32,
        q: Quant,
        any_coded: bool,
    ) -> Result<(), Damaged> {
        let mut transforms = self.read_ttmb(any_coded && cbp != 0)?;
        let scans = self.scans();
        for blk in (0..6).filter(|blk| cbp >> (5 - blk) & 1 == 1) {
            let mut block = [0; 64];
            let coded = self.inter_block(&mut transforms, q, scans, &mut block)?;
            self.add_inter(at, blk, &block, coded);
        }
        Ok(())
    }

    /// Adds `block`, the residual of block `blk` of the macroblock at `at`, to its prediction in
    /// the frame, and notes its transform and which of its quarters have coefficients.
    fn add_inter(
        &mut self,
        at: (usize, usize),
        blk: usize,
        block: &Block,
        (transform, quarters): Coded,
    ) {
        if let Some(mb) = self.mb_mut(at.0, at.1) {
            mb.set_block(blk, transform, quarters);
        }
        if self.left_out(blk) {
            return;
        }
        let (plane, start, pitch) = self.block_place(at.0, at.1, blk);
        let (data, _) = self.cur.plane_mut(plane);
        simd::add(data, start, pitch, block);
    }

    /// An intra macroblock of a P or B picture: `ac_coded` is its `more_present` flag.
    pub(crate) fn p_intra_mb(
        &mut self,
        mbx: usize,
        mby: usize,
        ac_coded: bool,
    ) -> Result<(), Damaged> {
        let mut q = self.edge_quant(mbx, mby);
        let (ac_pred, cbp);
        if ac_coded {
            ac_pred = self.bits.bit();
            cbp = self.read_cbp()?;
            if self.mquant_coded() {
                q = self.read_mquant()?;
            }
        } else {
            if self.mquant_coded() {
                q = self.read_mquant()?;
            }
            ac_pred = self.bits.bit();
            cbp = 0;
        }
        if let Some(mb) = self.mb_mut(mbx, mby) {
            mb.intra = 0x3F;
        }
        let rule = Rule::Inter(&self.scans().t8x8);
        for blk in 0..6 {
            let coded = cbp >> (5 - blk) & 1 == 1;
            let mut block = [0; 64];
            self.intra_block((mbx, mby), blk, q, (coded, ac_pred), rule, &mut block)?;
            self.place_intra(mbx, mby, blk, &block, 128);
        }
        Ok(())
    }

    /// A 4-MV macroblock.
    fn p_four_mv(&mut self, mbx: usize, mby: usize, skipped: bool) -> Result<(), Damaged> {
        let at = (mbx, mby);
        let cbp = if skipped { 0 } else { self.read_cbp()? };
        let mut data = [MvData::default(); 4];
        let mut mvs = [Mv::default(); 4];
        for (blk, (d, mv)) in data.iter_mut().zip(&mut mvs).enumerate() {
            if cbp >> (5 - blk) & 1 == 1 {
                *d = self.mv_data()?;
            }
            let (pre, ac) = self.predict_mv(&self.st.mv, at, blk, false);
            // A block coded intra has no vector, so no hybrid prediction either.
            *mv = if d.intra {
                Mv {
                    intra: true,
                    ..Mv::default()
                }
            } else {
                let pred = self.hybrid(pre, ac);
                self.add_mv(d, pred)
            };
            Self::store_mv(&mut self.st.mv, self.mb_w, at, blk, false, *mv);
        }
        let intra_count = mvs.iter().filter(|m| m.intra).count();
        let chroma_intra = intra_count >= 3;
        let mut intra_mask = 0u8;
        for (blk, m) in mvs.iter().enumerate() {
            intra_mask |= u8::from(m.intra) << blk;
        }
        if chroma_intra {
            intra_mask |= 0x30;
        }
        if let Some(mb) = self.mb_mut(mbx, mby) {
            mb.intra = intra_mask;
        }
        // The prediction of the inter blocks.
        let (motion, bicubic) = (self.motion(), self.bicubic());
        let chroma = four_mv_chroma(&mvs).map(|(x, y)| chroma_mv(x, y, self.c.fast_uv_mc));
        let mut out = Planes::of(self.cur, self.lines, at);
        if let Some(fwd) = self.fwd {
            for (blk, m) in mvs.iter().enumerate().filter(|(_, m)| !m.intra) {
                let place = ((blk & 1) * 8, (blk >> 1) * 8);
                let v = (i32::from(m.x), i32::from(m.y));
                motion.luma(fwd, at, place, v, (8, 8), bicubic, &mut out);
            }
            if let Some(c) = chroma {
                motion.chroma(fwd, at, motion.pull_back_chroma(c, at), &mut out);
            }
        }
        if let (Some(c), Some(mb)) = (chroma, self.mb_mut(mbx, mby)) {
            mb.chroma_mv = (c.0 as i16, c.1 as i16);
        }
        let any_more = data.iter().any(|d| d.more);
        if intra_mask == 0 && !any_more && cbp & 3 == 0 {
            return Ok(());
        }
        let q = self.mquant(mbx, mby)?;
        let ac_pred = (0..6).any(|blk| {
            intra_mask >> blk & 1 == 1 && self.intra_neighbour(mbx, mby, blk, intra_mask)
        }) && self.bits.bit();
        // Which blocks have coefficients: by the vectors' flags for luma, `CBPCY` for the rest.
        let coded = |blk: usize| match data.get(blk) {
            Some(d) => d.more,
            None => cbp >> (5 - blk) & 1 == 1,
        };
        let coded_inter = (0..6).any(|blk| intra_mask >> blk & 1 == 0 && coded(blk));
        let mut transforms = self.read_ttmb(coded_inter)?;
        let scans = self.scans();
        let rule = Rule::Inter(&scans.t8x8);
        for blk in 0..6 {
            if intra_mask >> blk & 1 == 1 {
                let mut block = [0; 64];
                self.intra_block(at, blk, q, (coded(blk), ac_pred), rule, &mut block)?;
                self.place_intra(mbx, mby, blk, &block, 128);
            } else if coded(blk) {
                let mut block = [0; 64];
                let coded = self.inter_block(&mut transforms, q, scans, &mut block)?;
                self.add_inter(at, blk, &block, coded);
            }
        }
        Ok(())
    }

    /// Whether intra block `blk` of the macroblock at (`mbx`, `mby`), whose intra blocks are
    /// `mask`, has an intra block above or to its left (figure 58's `is_nonzero_predictor`).
    fn intra_neighbour(&self, mbx: usize, mby: usize, blk: usize, mask: u8) -> bool {
        let (w, bx, by) = self.st.pred_place(mbx, mby, blk);
        let top = if blk < 4 {
            self.slice_top * 2
        } else {
            self.slice_top
        };
        let grid = self.st.preds(blk);
        let outside = |x: Option<usize>, y: Option<usize>| match (x, y) {
            (Some(x), Some(y)) if y >= top => grid
                .get(State::pred_at(blk, w, x, y))
                .is_some_and(|p| p.intra),
            _ => false,
        };
        let inside = |other: usize| mask >> other & 1 == 1;
        let above = match blk {
            2 | 3 => inside(blk - 2),
            _ => outside(Some(bx), by.checked_sub(1)),
        };
        let left = match blk {
            1 | 3 => inside(blk - 1),
            _ => outside(bx.checked_sub(1), Some(by)),
        };
        above || left
    }
}

/// The luma vector a 4-MV macroblock's colour difference vector derives from (figure 57):
/// None where three or four of its blocks are intra, and the colour difference blocks too.
pub(crate) fn four_mv_chroma(mvs: &[Mv; 4]) -> Option<(i32, i32)> {
    let mut inter = [(0i32, 0i32); 4];
    let mut count = 0;
    for m in mvs.iter().filter(|m| !m.intra) {
        if let Some(v) = inter.get_mut(count) {
            *v = (i32::from(m.x), i32::from(m.y));
        }
        count += 1;
    }
    let [a, b, c, d] = inter;
    match count {
        4 => Some((median4([a.0, b.0, c.0, d.0]), median4([a.1, b.1, c.1, d.1]))),
        3 => Some((median3(a.0, b.0, c.0), median3(a.1, b.1, c.1))),
        2 => Some(((a.0 + b.0) / 2, (a.1 + b.1) / 2)),
        _ => None,
    }
}
