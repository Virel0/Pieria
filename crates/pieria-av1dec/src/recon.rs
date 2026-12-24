//! The reconstruct process (7.12.3): a transform block's coefficients dequantized, inverse
//! transformed and added to its prediction.

use pieria_av1_tables::{QM_OFFSET, QM_TOTAL_SIZE, TX_SIZE_SQR_UP};

use crate::block::Block;
use crate::consts::{tx, tx_height, tx_width, txtype as t};
use crate::ec::Symbols;
use crate::frame::FrameCtx;
use crate::picture::of_either;
use crate::residual::TxBlock;
use crate::tile::Tile;
use crate::tools::Tool;
use crate::transform::{Transform, add_inverse};
use crate::util::{at, idx, round2};

/// The quantizer matrix of the block's transform size, if it uses one.
fn matrix<'m>(f: &FrameCtx<'m>, b: &Block, block: &TxBlock) -> Option<&'m [u8]> {
    let q = &f.hdr.quantization;
    let all = f.qmatrix?;
    if !q.using_qmatrix || b.plane_tx_type >= t::IDTX || b.lossless {
        return None;
    }
    let level = usize::from(match block.plane {
        0 => q.qm_y,
        1 => q.qm_u,
        _ => q.qm_v,
    });
    if level >= 15 {
        return None;
    }
    let start =
        (level * 2 + usize::from(block.plane > 0)) * QM_TOTAL_SIZE + idx(&QM_OFFSET, block.tx);
    all.get(start..)
}

impl<'a, S: Symbols> Tile<'a, S> {
    /// Counts the tools a transform block uses.
    fn count_transform(&mut self, b: &Block, block: &TxBlock) {
        let tools = &mut *self.to.tools;
        let (w, h) = (tx_width(block.tx), tx_height(block.tx));
        tools.hit(match idx(&TX_SIZE_SQR_UP, block.tx) {
            tx::T4X4 => Tool::Tx4,
            tx::T8X8 => Tool::Tx8,
            tx::T16X16 => Tool::Tx16,
            tx::T32X32 => Tool::Tx32,
            _ => Tool::Tx64,
        });
        tools.hit_if(w.max(h) == 2 * w.min(h), Tool::TxRect2);
        tools.hit_if(w.max(h) == 4 * w.min(h), Tool::TxRect4);
        if b.lossless {
            tools.hit(Tool::Lossless);
            return;
        }
        tools.hit(match b.plane_tx_type {
            t::DCT_DCT => Tool::TxDct,
            t::ADST_DCT | t::DCT_ADST | t::ADST_ADST => Tool::TxAdst,
            t::IDTX => Tool::TxIdentity,
            t::V_DCT..=t::H_FLIPADST => Tool::Tx1d,
            _ => Tool::TxFlip,
        });
    }

    /// What the levels of a transform block are dequantized with.
    pub(crate) fn dequant(&self, b: &Block, block: &TxBlock) -> Dequant<'a> {
        let shift = match block.tx {
            tx::T32X32 | tx::T16X32 | tx::T32X16 | tx::T16X64 | tx::T64X16 => 1,
            tx::T64X64 | tx::T32X64 | tx::T64X32 => 2,
            _ => 0,
        };
        let (dc_q, ac_q) = self.f.quant(block.plane, b.segment_id, self.current_q);
        Dequant {
            dc_q,
            ac_q,
            matrix: matrix(&self.f, b, block),
            shift,
            limit: 1 << (7 + self.f.bit_depth),
        }
    }

    /// `reconstruct( plane, startX, startY, txSz )`, for a block with coefficients, already
    /// dequantized.
    pub(crate) fn reconstruct(&mut self, b: &Block, block: &TxBlock) {
        self.count_transform(b, block);
        if matrix(&self.f, b, block).is_some() {
            self.to.tools.hit(Tool::QMatrix);
        }
        let transform = Transform {
            tx_size: block.tx,
            tx_type: b.plane_tx_type,
            lossless: b.lossless,
            bit_depth: self.f.bit_depth,
        };
        let place = [block.x, block.y];
        of_either!(&mut *self.to.picture, p => {
            if let Some(plane) = p.planes.get_mut(block.plane) {
                add_inverse(&transform, &mut self.coefs, plane, place, &mut self.mids);
            }
        });
    }
}

/// How a transform block's levels are dequantized: the dequantization functions (7.12.2) and
/// the first steps of the reconstruct process (7.12.3).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Dequant<'m> {
    dc_q: i32,
    ac_q: i32,
    matrix: Option<&'m [u8]>,
    /// `dqDenom` as a shift.
    shift: u32,
    /// The coefficients are held below this and from its negative on.
    limit: i32,
}

impl Dequant<'_> {
    /// `Dequant` for a coefficient of `level`, below `1 << 20`, and its sign, at `pos` in
    /// the block's rows.
    #[inline(always)]
    pub(crate) fn coef(&self, pos: usize, level: u32, negative: bool) -> i32 {
        let q = if pos == 0 { self.dc_q } else { self.ac_q };
        let q2 = match self.matrix {
            Some(m) => round2(q * i32::from(at(m, pos)), 5),
            None => q,
        };
        let magnitude = ((u64::from(level) * q2 as u64) & 0xFF_FFFF) as i32 >> self.shift;
        if negative {
            (-magnitude).max(-self.limit)
        } else {
            magnitude.min(self.limit - 1)
        }
    }
}
