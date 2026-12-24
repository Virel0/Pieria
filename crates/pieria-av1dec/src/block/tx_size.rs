//! Transform sizes (5.11.15 to 5.11.17): the size a block's transform blocks take, read as a
//! depth below the largest that fits.

use pieria_av1_tables::{MAX_TX_DEPTH, MAX_TX_SIZE_RECT, SPLIT_TX_SIZE};

use super::Block;
use crate::cdf;
use crate::consts::{TX_MODE_SELECT, block, block_height, block_width, tx, tx_height, tx_width};
use crate::ec::Symbols;
use crate::tile::Tile;
use crate::tools::Tool;
use crate::util::idx;

impl<S: Symbols> Tile<'_, S> {
    /// `get_above_tx_width( row, col )` (8.3.2, under `txfm_split`).
    pub(crate) fn above_tx_width(&self, b: &Block, row: usize, col: usize) -> usize {
        if row == b.row {
            if !b.avail_u {
                return 64;
            }
            let above = self.mi(row - 1, col);
            if above.skip && above.is_inter {
                return block_width(usize::from(above.size));
            }
        }
        tx_width(usize::from(self.mi(row.wrapping_sub(1), col).inter_tx_size))
    }

    /// `get_left_tx_height( row, col )`.
    pub(crate) fn left_tx_height(&self, b: &Block, row: usize, col: usize) -> usize {
        if col == b.col {
            if !b.avail_l {
                return 64;
            }
            let left = self.mi(row, col - 1);
            if left.skip && left.is_inter {
                return block_height(usize::from(left.size));
            }
        }
        tx_height(usize::from(self.mi(row, col.wrapping_sub(1)).inter_tx_size))
    }

    /// The context of `tx_depth` (8.3.2).
    fn tx_depth_ctx(&self, b: &Block, max_tx: usize) -> usize {
        let above_w = if !b.avail_u {
            0
        } else {
            let above = self.mi(b.row - 1, b.col);
            if above.is_inter {
                block_width(usize::from(above.size))
            } else {
                self.above_tx_width(b, b.row, b.col)
            }
        };
        let left_h = if !b.avail_l {
            0
        } else {
            let left = self.mi(b.row, b.col - 1);
            if left.is_inter {
                block_height(usize::from(left.size))
            } else {
                self.left_tx_height(b, b.row, b.col)
            }
        };
        usize::from(above_w >= tx_width(max_tx)) + usize::from(left_h >= tx_height(max_tx))
    }

    /// `read_tx_size( allowSelect )`.
    fn read_tx_size(&mut self, b: &mut Block, allow_select: bool) {
        if b.lossless {
            b.tx_size = tx::T4X4;
            return;
        }
        let max_tx = idx(&MAX_TX_SIZE_RECT, b.size);
        b.tx_size = max_tx;
        if b.size > block::B4X4 && allow_select && self.f.hdr.tx_mode == TX_MODE_SELECT {
            let ctx = self.tx_depth_ctx(b, max_tx);
            let table = match idx(&MAX_TX_DEPTH, b.size) {
                4 => cdf::TX_64X64,
                3 => cdf::TX_32X32,
                2 => cdf::TX_16X16,
                _ => cdf::TX_8X8,
            };
            let depth = self.read(table, ctx);
            for _ in 0..depth {
                b.tx_size = idx(&SPLIT_TX_SIZE, b.tx_size);
            }
            self.to.tools.hit_if(depth > 0, Tool::TxDepth);
        }
    }

    /// `read_block_tx_size( )`, for a block whose transform size is one for the whole block.
    pub(crate) fn read_block_tx_size(&mut self, b: &mut Block) {
        self.read_tx_size(b, !b.skip || !b.is_inter);
        let size = b.tx_size as u8;
        self.to
            .mi
            .each(b.col, b.row, b.w4, b.h4, |m| m.inter_tx_size = size);
    }
}
