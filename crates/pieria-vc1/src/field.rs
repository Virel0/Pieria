//! The macroblock layer of interlaced field P pictures (clause 10.3.5, table 94), and what a
//! field picture's decoding holds besides a frame's.

use pieria_headers::vc1::{FieldHeader, MvMode};

use crate::block::Damaged;
use crate::field_mv::{Diff, Scale, read_two_reference};
use crate::frame::Frame;
use crate::frame_mv::read_differential;
use crate::inter::INTERLACE;
use crate::intra::Rule;
use crate::mv::{median3, median4};
use crate::pic::Pic;
use crate::predict::Planes;
use crate::state::Mv;

/// What decoding a field picture holds besides a frame's.
pub(crate) struct FieldPic<'a> {
    pub(crate) h: FieldHeader,
    /// A second field's frame as its first field left it: the field of the other parity it
    /// predicts from.
    pub(crate) first: Option<&'a Frame>,
    /// A B field's later anchor: the vectors of its field of the same parity.
    pub(crate) colocated: &'a Motion,
    /// A B field's later anchor's `REFDIST`.
    pub(crate) anchor_distance: u8,
}

/// An anchor field's vectors as the direct mode of the B fields before it reads them
/// (clause 10.4.5.6): one for each macroblock, zero where it is intra.
#[derive(Debug, Clone, Default)]
pub(crate) struct Motion {
    pub(crate) mvs: Vec<Mv>,
    /// Whether they are in half samples.
    pub(crate) halfpel: bool,
}

/// What `MBMODE` says of a field picture's macroblock (tables 111 and 112).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FieldMode {
    Intra { cbp: bool },
    OneMv { cbp: bool, mv: bool },
    FourMv { cbp: bool },
}

/// The vector direct mode takes from an anchor's macroblock whose blocks' vectors are `mvs`
/// (figure 125).
fn representative(mvs: &[Mv; 4], four: bool) -> Mv {
    let [first, ..] = *mvs;
    if !four {
        return first;
    }
    let opposite = mvs.iter().filter(|m| m.opposite).count() > 2;
    let mut chosen = [(0i32, 0i32); 4];
    let mut count = 0;
    for m in mvs.iter().filter(|m| m.opposite == opposite) {
        if let Some(slot) = chosen.get_mut(count) {
            *slot = (i32::from(m.x), i32::from(m.y));
        }
        count += 1;
    }
    let [a, b, c, d] = chosen;
    let (x, y) = match count {
        4 => (median4([a.0, b.0, c.0, d.0]), median4([a.1, b.1, c.1, d.1])),
        3 => (median3(a.0, b.0, c.0), median3(a.1, b.1, c.1)),
        _ => ((a.0 + b.0) / 2, (a.1 + b.1) / 2),
    };
    Mv {
        x: x as i16,
        y: y as i16,
        intra: false,
        opposite,
    }
}

impl Pic<'_> {
    /// The field's vectors as a later B field's direct mode reads them.
    pub(crate) fn kept_motion(&self) -> Motion {
        let mut mvs = vec![Mv::default(); self.mb_w * self.mb_h];
        for (index, slot) in mvs.iter_mut().enumerate() {
            let at = (index % self.mb_w.max(1), index / self.mb_w.max(1));
            let Some(mb) = self.st.mbs.get(index).filter(|mb| mb.intra == 0) else {
                continue;
            };
            *slot = representative(&self.mb_mvs(at, false), mb.four_mv);
        }
        Motion {
            mvs,
            halfpel: self.halfpel(),
        }
    }

    /// Whether the field's macroblocks may have four vectors.
    #[inline]
    fn mixed(&self) -> bool {
        self.mv_mode() == MvMode::Mixed
    }

    /// Reads `MBMODE`.
    pub(crate) fn read_field_mode(&mut self) -> Result<FieldMode, Damaged> {
        let tables = if self.mixed() {
            &self.t.field.mode_mixed
        } else {
            &self.t.field.mode
        };
        let table = tables
            .get(usize::from(self.h.mbmodetab & 7))
            .ok_or(Damaged)?;
        Ok(match table.read(&mut self.bits).ok_or(Damaged)? {
            0 => FieldMode::Intra { cbp: false },
            1 => FieldMode::Intra { cbp: true },
            n @ 2..=5 => FieldMode::OneMv {
                cbp: n >= 4,
                mv: n & 1 == 1,
            },
            n => FieldMode::FourMv { cbp: n == 7 },
        })
    }

    /// Reads `MVDATA`, `BLKMVDATA`, `BMV1` or `BMV2`.
    pub(crate) fn field_mv_data(&mut self) -> Result<Diff, Damaged> {
        let h = self.h;
        if self.field.as_ref().is_none_or(|f| f.h.two_references) {
            let table = self.t.field.mv_two_ref.get(usize::from(h.mvtab & 7));
            return read_two_reference(
                &mut self.bits,
                table.ok_or(Damaged)?,
                h.mvrange,
                h.dmvrange,
            );
        }
        let table = self.t.mv_one_ref.get(usize::from(h.mvtab & 3));
        let (dx, dy) =
            read_differential(&mut self.bits, table.ok_or(Damaged)?, h.mvrange, h.dmvrange)?;
        Ok(Diff {
            dx,
            dy,
            other: false,
        })
    }

    /// Reads `4MVBP`: bit 3 the first block's.
    pub(crate) fn read_four_mv_pattern(&mut self) -> Result<u32, Damaged> {
        let tables = &self.t.modes.four_mv_bp;
        let table = tables.get(usize::from(self.h.four_mv_bp_tab & 3));
        table.ok_or(Damaged)?.read(&mut self.bits).ok_or(Damaged)
    }

    /// An intra macroblock of a field P or B picture.
    pub(crate) fn field_intra_mb(&mut self, at: (usize, usize), cbp: bool) -> Result<(), Damaged> {
        let intra = Mv {
            intra: true,
            ..Mv::default()
        };
        Self::store_mv(&mut self.st.mv, self.mb_w, at, 0, true, intra);
        Self::store_mv(&mut self.st.mv_back, self.mb_w, at, 0, true, intra);
        let q = self.mquant(at.0, at.1)?;
        let ac_pred = self.bits.bit();
        let cbp = if cbp { self.read_interlace_cbp()? } else { 0 };
        if let Some(mb) = self.mb_mut(at.0, at.1) {
            mb.intra = 0x3F;
        }
        let rule = Rule::Inter(&INTERLACE.t8x8);
        for blk in 0..6 {
            let coded = cbp >> (5 - blk) & 1 == 1;
            let mut block = [0; 64];
            self.intra_block(at, blk, q, (coded, ac_pred), rule, &mut block)?;
            self.place_intra(at.0, at.1, blk, &block, 128);
        }
        Ok(())
    }

    /// The scaling of the field's forward predictors: by `REFDIST` in a P field.
    pub(crate) fn forward_scale(&self) -> Scale {
        let (second, distance) = self
            .field
            .as_ref()
            .map_or((false, 0), |f| (f.h.second, f.h.refdist));
        Scale::forward(second, distance)
    }

    /// Reads the residual of an inter macroblock, `cbp` saying whether `CBPCY` is coded, and
    /// adds it to the prediction the frame holds.
    pub(crate) fn field_residual(&mut self, at: (usize, usize), cbp: bool) -> Result<(), Damaged> {
        let cbp = if cbp { self.read_interlace_cbp()? } else { 0 };
        let q = if cbp != 0 {
            self.mquant(at.0, at.1)?
        } else {
            self.edge_quant(at.0, at.1)
        };
        self.inter_blocks(at, cbp, q, cbp != 0)
    }

    /// Decodes the macroblock at (`mbx`, `mby`) of a field P picture.
    pub(crate) fn field_p_mb(&mut self, mbx: usize, mby: usize) -> Result<(), Damaged> {
        let at = (mbx, mby);
        let mode = self.read_field_mode()?;
        let slice = self.slice_top as u16;
        if let Some(mb) = self.mb_mut(mbx, mby) {
            mb.decoded = true;
            mb.slice = slice;
            mb.overlap = true;
            mb.four_mv = matches!(mode, FieldMode::FourMv { .. });
        }
        let scale = self.forward_scale();
        let (cbp, four) = match mode {
            FieldMode::Intra { cbp } => return self.field_intra_mb(at, cbp),
            FieldMode::OneMv { cbp, mv } => {
                let d = if mv {
                    self.field_mv_data()?
                } else {
                    Diff::default()
                };
                let mv = self.field_mv(false, at, 0, true, &d, &scale, true);
                Self::store_mv(&mut self.st.mv, self.mb_w, at, 0, true, mv);
                (cbp, false)
            }
            FieldMode::FourMv { cbp } => {
                let pattern = self.read_four_mv_pattern()?;
                for blk in 0..4 {
                    let d = if pattern >> (3 - blk) & 1 == 1 {
                        self.field_mv_data()?
                    } else {
                        Diff::default()
                    };
                    let mv = self.field_mv(false, at, blk, false, &d, &scale, true);
                    Self::store_mv(&mut self.st.mv, self.mb_w, at, blk, false, mv);
                }
                (cbp, true)
            }
        };
        let mvs = self.mb_mvs(at, false);
        let motion = self.field_motion();
        let mut out = Planes::of(self.cur, self.lines, at);
        let (c, opposite) = motion.macroblock(at, &mvs, four, false, &mut out);
        if let Some(mb) = self.mb_mut(mbx, mby) {
            mb.chroma_mv = (c.0 as i16, c.1 as i16);
            mb.chroma_opposite = opposite;
        }
        self.field_residual(at, cbp)
    }
}
