//! The reconstruct process (7.12.3): a transform block's coefficients dequantized, inverse
//! transformed and added to its prediction.

use pieria_av1_tables::{QM_OFFSET, QM_TOTAL_SIZE, TX_SIZE_SQR_UP};

use crate::block::Block;
use crate::consts::{tx, tx_height, tx_width, txtype as t};
use crate::ec::Symbols;
use crate::frame::FrameCtx;
use crate::residual::TxBlock;
use crate::tile::Tile;
use crate::tools::Tool;
use crate::transform::{Transform, inverse_2d};
use crate::util::{at, clip1, idx, round2};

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

impl<S: Symbols> Tile<'_, S> {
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

    /// `reconstruct( plane, startX, startY, txSz )`, for a block of `eob` coefficients.
    pub(crate) fn reconstruct(&mut self, b: &Block, block: &TxBlock, eob: usize) {
        let _ = eob;
        self.count_transform(b, block);
        let tx_size = block.tx;
        let (w, h) = (tx_width(tx_size), tx_height(tx_size));
        let (tw, th) = (w.min(32), h.min(32));
        let depth = self.f.bit_depth;
        let denom_shift = match tx_size {
            tx::T32X32 | tx::T16X32 | tx::T32X16 | tx::T16X64 | tx::T64X16 => 1,
            tx::T64X64 | tx::T32X64 | tx::T64X32 => 2,
            _ => 0,
        };
        let (dc_q, ac_q) = self.f.quant(block.plane, b.segment_id, self.current_q);
        let matrix = matrix(&self.f, b, block);
        let limit = 1i64 << (7 + depth);
        let mut dequant = std::mem::take(&mut self.dequant);
        for (i, (dq, &level)) in dequant
            .iter_mut()
            .zip(&self.quant)
            .take(tw * th)
            .enumerate()
        {
            if level == 0 {
                *dq = 0;
                continue;
            }
            let q = if i == 0 { dc_q } else { ac_q };
            let q2 = match matrix {
                Some(m) => round2(q * i32::from(at(m, i)), 5),
                None => q,
            };
            let product = i64::from(level) * i64::from(q2);
            // Dividing the magnitude by a power of two is a shift.
            let magnitude = (product.abs() & 0xFF_FFFF) >> denom_shift;
            *dq = (magnitude * product.signum()).clamp(-limit, limit - 1) as i32;
        }
        if matrix.is_some() {
            self.to.tools.hit(Tool::QMatrix);
        }
        let transform = Transform {
            tx_size,
            tx_type: b.plane_tx_type,
            lossless: b.lossless,
            bit_depth: depth,
        };
        let mut residual = std::mem::take(&mut self.scratch);
        inverse_2d(&transform, &dequant, &mut residual);
        let flip_ud = matches!(
            b.plane_tx_type,
            t::FLIPADST_DCT | t::FLIPADST_ADST | t::V_FLIPADST | t::FLIPADST_FLIPADST
        );
        let flip_lr = matches!(
            b.plane_tx_type,
            t::DCT_FLIPADST | t::ADST_FLIPADST | t::H_FLIPADST | t::FLIPADST_FLIPADST
        );
        if let Some(plane) = self.to.picture.planes.get_mut(block.plane) {
            for (i, row) in residual.chunks_exact(w).take(h).enumerate() {
                let yy = if flip_ud { h - i - 1 } else { i };
                let to = plane.row_mut(block.x, block.y + yy, w);
                for (xx, sample) in to.iter_mut().enumerate() {
                    let j = if flip_lr { w - xx - 1 } else { xx };
                    *sample = clip1(i32::from(*sample).saturating_add(at(row, j)), depth);
                }
            }
        }
        self.dequant = dequant;
        self.scratch = residual;
    }
}
