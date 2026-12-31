//! The macroblock layer of progressive I and BI pictures (clause 8.1.2, tables 27 and 28).

use crate::block::Damaged;
use crate::intra::Rule;
use crate::pic::Pic;
use crate::simd;
use crate::state::Quant;
use crate::transform::Block;

impl Pic<'_> {
    /// Predicts the luma bits of an I picture's `CBPCY` from the blocks around (figure 34):
    /// `decoded` is the code's value, the result the pattern.
    pub(crate) fn predict_cbp(&mut self, mbx: usize, mby: usize, decoded: u32) -> u32 {
        let w = self.mb_w * 2;
        let top = self.slice_top * 2;
        let mut cbp = decoded & 3;
        for blk in 0..4 {
            let (bx, by) = (mbx * 2 + (blk & 1), mby * 2 + (blk >> 1));
            let get = |x: Option<usize>, y: Option<usize>| -> u8 {
                match (x, y) {
                    (Some(x), Some(y)) if y >= top => {
                        self.st.coded_y.get(y * w + x).copied().unwrap_or(0)
                    }
                    _ => 0,
                }
            };
            let (left, up) = (bx.checked_sub(1), by.checked_sub(1));
            let (lt, t, l) = (get(left, up), get(Some(bx), up), get(left, Some(by)));
            let predicted = if lt == t { l } else { t };
            let bit = predicted ^ (decoded >> (5 - blk) & 1) as u8;
            if let Some(c) = self.st.coded_y.get_mut(by * w + bx) {
                *c = bit;
            }
            cbp |= u32::from(bit) << (5 - blk);
        }
        cbp
    }

    /// Hands a decoded intra block on: to the rows waiting for overlap smoothing, or to the
    /// frame, `bias` added.
    #[inline]
    pub(crate) fn place_intra(
        &mut self,
        mbx: usize,
        mby: usize,
        blk: usize,
        block: &Block,
        bias: i16,
    ) {
        if self.left_out(blk) {
            return;
        }
        if self.overlap {
            self.rows.store(mbx, blk, block, false);
        } else {
            let (plane, start, pitch) = self.block_place(mbx, mby, blk);
            let (data, _) = self.cur.plane_mut(plane);
            simd::put(data, start, pitch, block, bias);
        }
    }

    /// Decodes the macroblock at (`mbx`, `mby`) of a progressive I or BI picture.
    pub(crate) fn intra_mb(&mut self, mbx: usize, mby: usize) -> Result<(), Damaged> {
        let index = mby * self.mb_w + mbx;
        let advanced = self.advanced();
        let h = self.h;
        let decoded = self.t.cbpcy_i.read(&mut self.bits).ok_or(Damaged)?;
        let cbp = self.predict_cbp(mbx, mby, decoded);
        let ac_pred = if advanced {
            self.plane_bit(h.planes.acpred.as_ref(), index)
        } else {
            self.bits.bit()
        };
        // Conditional overlap (clause 8.5.2): by the picture, or by this macroblock's flag.
        let overlap = self.overlap
            && (!advanced
                || h.pquant >= 9
                || h.condover == 2
                || (h.condover == 3 && self.plane_bit(h.planes.overflags.as_ref(), index)));
        let q: Quant = self.mquant(mbx, mby)?;
        let slice = self.slice_top as u16;
        if let Some(mb) = self.mb_mut(mbx, mby) {
            mb.intra = 0x3F;
            mb.overlap = overlap;
            mb.decoded = true;
            mb.slice = slice;
        }
        let (rule, bias) = if advanced {
            (Rule::AdvancedIntra, 128)
        } else {
            // Without overlap smoothing the DC predictors carry the 128 (clause 8.1.3.10).
            (Rule::SimpleMainIntra, 0)
        };
        for blk in 0..6 {
            let coded = cbp >> (5 - blk) & 1 == 1;
            let mut block = [0; 64];
            self.intra_block((mbx, mby), blk, q, (coded, ac_pred), rule, &mut block)?;
            self.place_intra(mbx, mby, blk, &block, bias);
        }
        Ok(())
    }
}
