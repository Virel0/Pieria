//! The first steps of the reconstruct process (7.12.3): a transform block's coefficients
//! dequantized, as they are read or painted. The painter does the rest.

use pieria_av1_tables::{QM_OFFSET, QM_TOTAL_SIZE, TX_SIZE_SQR_UP};

use crate::block::Block;
use crate::consts::{tx, tx_height, tx_width, tx_width_log2, txtype as t};
use crate::ec::Symbols;
use crate::frame::FrameCtx;
use crate::residual::TxBlock;
use crate::tile::Tile;
use crate::tools::Tool;
use crate::transform::COEF_SIDE;
use crate::util::{at, idx, round2};

/// What a transform block's coefficients are dequantized by.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Quantized {
    pub(crate) plane: usize,
    pub(crate) tx: usize,
    pub(crate) tx_type: usize,
    pub(crate) lossless: bool,
}

/// The quantizer matrix of the block's transform size, if it uses one.
fn matrix<'m>(f: &FrameCtx<'m>, block: &Quantized) -> Option<&'m [u8]> {
    let q = &f.hdr.quantization;
    let all = f.qmatrix?;
    if !q.using_qmatrix || block.tx_type >= t::IDTX || block.lossless {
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
    pub(crate) fn count_transform(&mut self, b: &Block, block: &TxBlock) {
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
        let quantized = Quantized {
            plane: block.plane,
            tx: block.tx,
            tx_type: b.plane_tx_type,
            lossless: b.lossless,
        };
        tools.hit_if(matrix(&self.f, &quantized).is_some(), Tool::QMatrix);
        tools.hit(match b.plane_tx_type {
            t::DCT_DCT => Tool::TxDct,
            t::ADST_DCT | t::DCT_ADST | t::ADST_ADST => Tool::TxAdst,
            t::IDTX => Tool::TxIdentity,
            t::V_DCT..=t::H_FLIPADST => Tool::Tx1d,
            _ => Tool::TxFlip,
        });
    }
}

impl<'m> Dequant<'m> {
    /// What the levels of `block` are dequantized with, in a block of quantizer index
    /// `q_index`.
    pub(crate) fn of(f: &FrameCtx<'m>, block: &Quantized, q_index: u8) -> Self {
        let shift = match block.tx {
            tx::T32X32 | tx::T16X32 | tx::T32X16 | tx::T16X64 | tx::T64X16 => 1,
            tx::T64X64 | tx::T32X64 | tx::T64X32 => 2,
            _ => 0,
        };
        let (dc_q, ac_q) = f.quant(block.plane, q_index);
        Self {
            dc_q,
            ac_q,
            matrix: matrix(f, block),
            bwl: tx_width_log2(block.tx).min(5),
            shift,
            limit: 1 << (7 + f.bit_depth),
        }
    }
}

/// How a transform block's levels are dequantized: the dequantization functions (7.12.2) and
/// the first steps of the reconstruct process (7.12.3).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Dequant<'m> {
    dc_q: i32,
    ac_q: i32,
    matrix: Option<&'m [u8]>,
    /// The log2 of the width of the block as coded, and of the matrix's.
    bwl: usize,
    /// `dqDenom` as a shift.
    shift: u32,
    /// The coefficients are held below this and from its negative on.
    limit: i32,
}

impl Dequant<'_> {
    /// `Dequant` for a coefficient of `level`, below `1 << 20`, and its sign, at `place` of
    /// the block's (`transform::Coefs`).
    #[inline(always)]
    pub(crate) fn coef(&self, place: usize, level: u32, negative: bool) -> i32 {
        let q = if place == 0 { self.dc_q } else { self.ac_q };
        let q2 = match self.matrix {
            Some(m) => {
                let (row, col) = (place % COEF_SIDE, place / COEF_SIDE);
                round2(q * i32::from(at(m, (row << self.bwl) + col)), 5)
            }
            None => q,
        };
        let magnitude = ((u64::from(level) * q2 as u64) & 0xFF_FFFF) as i32 >> self.shift;
        // Without a branch, as nobody can foresee a sign: from `-limit` to `limit - 1`.
        let sign = -i32::from(negative);
        (magnitude.min(self.limit - 1 - sign) ^ sign) - sign
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_coefficient_is_held_to_the_range_of_its_sign() {
        let limit = 1 << 15;
        let dequant = Dequant {
            dc_q: 1,
            ac_q: 4,
            matrix: None,
            bwl: 2,
            shift: 0,
            limit,
        };
        let both = |place, level| [false, true].map(|sign| dequant.coef(place, level, sign));
        assert_eq!(both(0, 0), [0, 0]);
        assert_eq!(both(0, 7), [7, -7]);
        assert_eq!(both(1, 7), [28, -28]);
        assert_eq!(both(0, 32767), [32767, -32767]);
        assert_eq!(both(0, 32768), [limit - 1, -limit]);
        assert_eq!(both(0, 40000), [limit - 1, -limit]);
        assert_eq!(both(1, 8191), [32764, -32764]);
        assert_eq!(both(1, 8192), [limit - 1, -limit]);
    }
}
