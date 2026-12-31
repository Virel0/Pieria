//! The macroblock layer of interlaced frame pictures (clauses 10.5 to 10.8, tables 90 to 92).

use pieria_headers::vc1::PictureType;

use crate::block::Damaged;
use crate::frame::Lines;
use crate::frame_mv::{Target, read_differential};
use crate::inter::INTERLACE;
use crate::intra::Rule;
use crate::mv::smod;
use crate::pic::Pic;
use crate::predict::Planes;
use crate::simd;
use crate::state::{Mv, MvType, Quant};
use crate::transform::Block;

/// What `MBMODE` says of an inter macroblock (clause 10.7.3.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Mode {
    pub(crate) mv_type: MvType,
    /// For 1-MV: whether a differential is coded.
    pub(crate) mv_present: bool,
    /// Whether `CBPCY` is coded.
    pub(crate) coded: bool,
    /// `FIELDTX` as the mode implies it.
    pub(crate) field_tx: bool,
}

/// The rows of tables 160 to 167 after the five 1-MV ones, three to a vector type.
const TYPES: [MvType; 3] = [MvType::TwoField, MvType::FourFrame, MvType::FourField];

/// The mode of row `row` of an `MBMODE` table, or None for the intra row; `four` says
/// whether the table has the 4-MV rows.
pub(crate) fn mode_of(row: u32, four: bool) -> Option<Mode> {
    let (mv_type, mv_present, transform) = match row {
        0..=2 => (MvType::OneMv, true, row),
        3 | 4 => (MvType::OneMv, false, row - 3),
        5..=7 => (MvType::TwoField, false, row - 5),
        8..=13 if four => (*TYPES.get((row as usize - 5) / 3)?, false, (row - 5) % 3),
        _ => return None,
    };
    Some(Mode {
        mv_type,
        mv_present,
        coded: transform != 2,
        // Frame, field, or no coefficients: then as the vectors are.
        field_tx: transform == 1 || (transform == 2 && mv_type.field()),
    })
}

impl Pic<'_> {
    /// Where block `blk` of the macroblock at (`mbx`, `mby`) lies, its luma blocks holding
    /// alternate lines where `field_tx`: the plane, the start and the distance between lines.
    #[inline]
    pub(crate) fn frame_block_place(
        &self,
        (mbx, mby): (usize, usize),
        blk: usize,
        field_tx: bool,
    ) -> (usize, usize, usize) {
        if blk >= 4 || !field_tx {
            return self.block_place(mbx, mby, blk);
        }
        let stride = self.cur.stride[0];
        let start = (mby * 16 + (blk >> 1)) * stride + mbx * 16 + (blk & 1) * 8;
        (0, start, stride * 2)
    }

    /// Writes intra block `blk`, or keeps it for overlap smoothing.
    fn place_frame_intra(&mut self, at: (usize, usize), blk: usize, field_tx: bool, block: &Block) {
        if self.left_out(blk) {
            return;
        }
        if self.overlap {
            self.rows.store(at.0, blk, block, field_tx);
        } else {
            let (plane, start, pitch) = self.frame_block_place(at, blk, field_tx);
            let (data, _) = self.cur.plane_mut(plane);
            simd::put(data, start, pitch, block, 128);
        }
    }

    /// Decodes the six blocks of an intra macroblock.
    fn frame_intra_blocks(
        &mut self,
        at: (usize, usize),
        cbp: u32,
        q: Quant,
        ac_pred: bool,
        field_tx: bool,
    ) -> Result<(), Damaged> {
        for blk in 0..6 {
            let coded = cbp >> (5 - blk) & 1 == 1;
            let mut block = [0; 64];
            self.intra_block(
                at,
                blk,
                q,
                (coded, ac_pred),
                Rule::InterlacedFrame,
                &mut block,
            )?;
            self.place_frame_intra(at, blk, field_tx, &block);
        }
        Ok(())
    }

    /// Decodes the macroblock at (`mbx`, `mby`) of an interlaced frame I or BI picture.
    pub(crate) fn frame_intra_mb(&mut self, mbx: usize, mby: usize) -> Result<(), Damaged> {
        let index = mby * self.mb_w + mbx;
        let h = self.h;
        let field_tx = self.plane_bit(h.planes.fieldtx.as_ref(), index);
        let decoded = self.t.cbpcy_i.read(&mut self.bits).ok_or(Damaged)?;
        let cbp = self.predict_cbp(mbx, mby, decoded);
        let ac_pred = self.plane_bit(h.planes.acpred.as_ref(), index);
        let overlap = self.overlap
            && (h.pquant >= 9
                || h.condover == 2
                || (h.condover == 3 && self.plane_bit(h.planes.overflags.as_ref(), index)));
        let q = self.mquant(mbx, mby)?;
        let slice = self.slice_top as u16;
        if let Some(mb) = self.mb_mut(mbx, mby) {
            mb.intra = 0x3F;
            mb.overlap = overlap;
            mb.decoded = true;
            mb.slice = slice;
            mb.field_tx = field_tx;
        }
        self.frame_intra_blocks((mbx, mby), cbp, q, ac_pred, field_tx)
    }

    /// An intra macroblock of an interlaced frame P or B picture (table 91).
    pub(crate) fn frame_p_intra(&mut self, mbx: usize, mby: usize) -> Result<(), Damaged> {
        let field_tx = self.bits.bit();
        let cbp = if self.bits.bit() {
            self.read_interlace_cbp()?
        } else {
            0
        };
        let ac_pred = self.bits.bit();
        let q = self.mquant(mbx, mby)?;
        if let Some(mb) = self.mb_mut(mbx, mby) {
            mb.intra = 0x3F;
            mb.field_tx = field_tx;
        }
        let zero = Mv::default();
        Self::store_mv(&mut self.st.mv, self.mb_w, (mbx, mby), 0, true, zero);
        Self::store_mv(&mut self.st.mv_back, self.mb_w, (mbx, mby), 0, true, zero);
        self.frame_intra_blocks((mbx, mby), cbp, q, ac_pred, field_tx)
    }

    /// Reads `CBPCY` of an interlaced P or B picture: never zero.
    pub(crate) fn read_interlace_cbp(&mut self) -> Result<u32, Damaged> {
        let table = self.t.cbpcy_interlace.get(usize::from(self.h.cbptab & 7));
        Ok(table.ok_or(Damaged)?.read(&mut self.bits).ok_or(Damaged)? + 1)
    }

    /// Reads `MBMODE`: the inter macroblock's mode, or None for an intra macroblock.
    pub(crate) fn read_frame_mode(&mut self) -> Result<Option<Mode>, Damaged> {
        let four = self.h.four_mv_switch && self.h.kind == PictureType::P;
        let tables = if four {
            &self.t.modes.frame_mode_four
        } else {
            &self.t.modes.frame_mode
        };
        let table = tables
            .get(usize::from(self.h.mbmodetab & 3))
            .ok_or(Damaged)?;
        let row = table.read(&mut self.bits).ok_or(Damaged)?;
        Ok(mode_of(row, four))
    }

    /// Reads a vector's differential where `present`, and adds it to `target`'s predictor
    /// from the forward (or `back`ward) vectors (clause 10.7.3.7).
    pub(crate) fn frame_mv(
        &mut self,
        at: (usize, usize),
        target: Target,
        present: bool,
        back: bool,
    ) -> Result<Mv, Damaged> {
        let (dx, dy) = if present {
            let table = self.t.mv_one_ref.get(usize::from(self.h.mvtab & 3));
            let (range, extend) = (self.h.mvrange, self.h.dmvrange);
            read_differential(&mut self.bits, table.ok_or(Damaged)?, range, extend)?
        } else {
            (0, 0)
        };
        let grid = if back { &self.st.mv_back } else { &self.st.mv };
        let (px, py) = self.predict_frame_mv(grid, at, target);
        let (rx, ry) = self.mv_range();
        Ok(Mv {
            x: smod(dx + px, rx) as i16,
            y: smod(dy + py, ry) as i16,
            ..Mv::default()
        })
    }

    /// Stores `mv` as `target`'s vector in the forward (or `back`ward) vectors.
    pub(crate) fn store_frame_mv(
        &mut self,
        at: (usize, usize),
        target: Target,
        mv: Mv,
        back: bool,
    ) {
        let w = self.mb_w;
        let grid = if back {
            &mut self.st.mv_back
        } else {
            &mut self.st.mv
        };
        match target {
            Target::Frame => Self::store_mv(grid, w, at, 0, true, mv),
            Target::FrameBlock(b) | Target::FieldBlock(b) => {
                Self::store_mv(grid, w, at, b, false, mv);
            }
            Target::Field(bottom) => {
                Self::store_mv(grid, w, at, usize::from(bottom) * 2, false, mv);
                Self::store_mv(grid, w, at, usize::from(bottom) * 2 + 1, false, mv);
            }
        }
    }

    /// Decodes the macroblock at (`mbx`, `mby`) of an interlaced frame P picture.
    pub(crate) fn frame_p_mb(&mut self, mbx: usize, mby: usize) -> Result<(), Damaged> {
        let index = mby * self.mb_w + mbx;
        let at = (mbx, mby);
        let h = self.h;
        let skipped = self.plane_bit(h.planes.skipmb.as_ref(), index);
        let slice = self.slice_top as u16;
        if let Some(mb) = self.mb_mut(mbx, mby) {
            mb.decoded = true;
            mb.skipped = skipped;
            mb.slice = slice;
            mb.overlap = true;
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
        if let Some(mb) = self.mb_mut(mbx, mby) {
            mb.mv_type = mode.mv_type;
            mb.field_tx = mode.field_tx;
        }
        let cbp = if mode.coded {
            self.read_interlace_cbp()?
        } else {
            0
        };
        // Which vectors have differentials, the first in the highest bit.
        let (targets, pattern): ([Target; 4], u32) = match mode.mv_type {
            MvType::OneMv => ([Target::Frame; 4], u32::from(mode.mv_present) << 3),
            MvType::TwoField => {
                let table = self.t.modes.two_mv_bp.get(usize::from(h.two_mv_bp_tab & 3));
                let p = table.ok_or(Damaged)?.read(&mut self.bits).ok_or(Damaged)?;
                (
                    [
                        Target::Field(false),
                        Target::Field(true),
                        Target::Frame,
                        Target::Frame,
                    ],
                    p << 2,
                )
            }
            MvType::FourFrame | MvType::FourField => {
                let table = self
                    .t
                    .modes
                    .four_mv_bp
                    .get(usize::from(h.four_mv_bp_tab & 3));
                let p = table.ok_or(Damaged)?.read(&mut self.bits).ok_or(Damaged)?;
                let block = |b| {
                    if mode.mv_type == MvType::FourFrame {
                        Target::FrameBlock(b)
                    } else {
                        Target::FieldBlock(b)
                    }
                };
                ([block(0), block(1), block(2), block(3)], p)
            }
        };
        let count = match mode.mv_type {
            MvType::OneMv => 1,
            MvType::TwoField => 2,
            _ => 4,
        };
        for (i, target) in targets.into_iter().take(count).enumerate() {
            let mv = self.frame_mv(at, target, pattern >> (3 - i) & 1 == 1, false)?;
            self.store_frame_mv(at, target, mv, false);
        }
        let (motion, mvs) = (self.motion(), self.mb_mvs(at, false));
        let mut out = Planes::of(self.cur, Lines::FRAME, at);
        if let Some(fwd) = self.fwd {
            motion.frame_mb(fwd, at, mode.mv_type, &mvs, &mut out);
        }
        self.frame_residual(at, cbp, mode.field_tx)
    }

    /// Decodes the coded blocks of an inter macroblock and adds them to its prediction, which
    /// the frame holds.
    pub(crate) fn frame_residual(
        &mut self,
        at: (usize, usize),
        cbp: u32,
        field_tx: bool,
    ) -> Result<(), Damaged> {
        if cbp == 0 {
            return Ok(());
        }
        let q = self.mquant(at.0, at.1)?;
        let mut transforms = self.read_ttmb(true)?;
        for blk in 0..6 {
            if cbp >> (5 - blk) & 1 == 0 {
                continue;
            }
            let mut block = [0; 64];
            let coded = self.inter_block(&mut transforms, q, &INTERLACE, &mut block)?;
            let (transform, quarters) = coded;
            if let Some(mb) = self.mb_mut(at.0, at.1) {
                mb.set_block(blk, transform, quarters);
            }
            if self.left_out(blk) {
                continue;
            }
            let (plane, start, pitch) = self.frame_block_place(at, blk, field_tx);
            let (data, _) = self.cur.plane_mut(plane);
            simd::add(data, start, pitch, &block);
        }
        Ok(())
    }
}
