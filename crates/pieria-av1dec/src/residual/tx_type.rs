//! Transform types (5.11.40, 5.11.47 and 5.11.48) and the scan order that follows from one
//! (5.11.41).

use pieria_av1_tables as tables;

use super::TxBlock;
use crate::block::Block;
use crate::cdf;
use crate::consts::{tx, tx_height, tx_width, txtype};
use crate::ec::Symbols;
use crate::tile::Tile;
use crate::util::{at, idx};

/// The transform sets: `TX_SET_DCTONLY`, `TX_SET_INTRA_1` and `_2`, `TX_SET_INTER_1` to `_3`.
const SET_DCT_ONLY: usize = 0;

/// `get_tx_class( txType )`: 0 two-dimensional, 1 horizontal, 2 vertical.
pub(crate) fn tx_class(tx_type: usize) -> usize {
    match tx_type {
        txtype::V_DCT | txtype::V_ADST | txtype::V_FLIPADST => 2,
        txtype::H_DCT | txtype::H_ADST | txtype::H_FLIPADST => 1,
        _ => 0,
    }
}

/// `get_scan( txSz )` for a block of `tx_type`.
pub(crate) fn scan(tx_size: usize, tx_type: usize) -> &'static [u16] {
    use tables::*;
    if tx_size == tx::T16X64 {
        return &DEFAULT_SCAN_16X32;
    }
    if tx_size == tx::T64X16 {
        return &DEFAULT_SCAN_32X16;
    }
    if idx(&TX_SIZE_SQR_UP, tx_size) == tx::T64X64 {
        return &DEFAULT_SCAN_32X32;
    }
    // By transform size: the default scan, and the row and column scans of the sizes that
    // have them.
    let (default, row, col): (&[u16], &[u16], &[u16]) =
        match (tx_width(tx_size), tx_height(tx_size)) {
            (4, 4) => (&DEFAULT_SCAN_4X4, &MROW_SCAN_4X4, &MCOL_SCAN_4X4),
            (4, 8) => (&DEFAULT_SCAN_4X8, &MROW_SCAN_4X8, &MCOL_SCAN_4X8),
            (8, 4) => (&DEFAULT_SCAN_8X4, &MROW_SCAN_8X4, &MCOL_SCAN_8X4),
            (8, 8) => (&DEFAULT_SCAN_8X8, &MROW_SCAN_8X8, &MCOL_SCAN_8X8),
            (8, 16) => (&DEFAULT_SCAN_8X16, &MROW_SCAN_8X16, &MCOL_SCAN_8X16),
            (16, 8) => (&DEFAULT_SCAN_16X8, &MROW_SCAN_16X8, &MCOL_SCAN_16X8),
            (16, 16) => (&DEFAULT_SCAN_16X16, &MROW_SCAN_16X16, &MCOL_SCAN_16X16),
            (4, 16) => (&DEFAULT_SCAN_4X16, &MROW_SCAN_4X16, &MCOL_SCAN_4X16),
            (16, 4) => (&DEFAULT_SCAN_16X4, &MROW_SCAN_16X4, &MCOL_SCAN_16X4),
            (16, 32) => (&DEFAULT_SCAN_16X32, &[], &[]),
            (32, 16) => (&DEFAULT_SCAN_32X16, &[], &[]),
            (8, 32) => (&DEFAULT_SCAN_8X32, &[], &[]),
            (32, 8) => (&DEFAULT_SCAN_32X8, &[], &[]),
            _ => (&DEFAULT_SCAN_32X32, &[], &[]),
        };
    match tx_class(tx_type) {
        2 if !row.is_empty() => row,
        1 if !col.is_empty() => col,
        _ => default,
    }
}

impl<S: Symbols> Tile<'_, S> {
    /// `get_tx_set( txSz )`.
    pub(crate) fn tx_set(&self, b: &Block, tx_size: usize) -> usize {
        let sqr = idx(&tables::TX_SIZE_SQR, tx_size);
        let sqr_up = idx(&tables::TX_SIZE_SQR_UP, tx_size);
        if sqr_up > tx::T32X32 {
            return SET_DCT_ONLY;
        }
        let reduced = self.f.hdr.reduced_tx_set;
        if b.is_inter {
            if reduced || sqr_up == tx::T32X32 {
                3
            } else if sqr == tx::T16X16 {
                2
            } else {
                1
            }
        } else if sqr_up == tx::T32X32 {
            SET_DCT_ONLY
        } else if reduced || sqr == tx::T16X16 {
            2
        } else {
            1
        }
    }

    /// `transform_type( x4, y4, txSz )`: reads a luma transform block's type and keeps it for
    /// the blocks it covers.
    pub(crate) fn transform_type(&mut self, b: &Block, block: &TxBlock) {
        let set = self.tx_set(b, block.tx);
        let sqr = idx(&tables::TX_SIZE_SQR, block.tx);
        let q = if self.f.hdr.segmentation.segmentation_enabled {
            self.f.qindex(true, b.segment_id, self.current_q)
        } else {
            i32::from(self.f.hdr.quantization.base_q_idx)
        };
        let tx_type = if set == SET_DCT_ONLY || q <= 0 {
            txtype::DCT_DCT
        } else if b.is_inter {
            let (table, index, inverse): (_, _, &[u8]) = match set {
                1 => (
                    cdf::INTER_TX_TYPE_SET1,
                    sqr,
                    &tables::TX_TYPE_INTER_INV_SET1,
                ),
                2 => (cdf::INTER_TX_TYPE_SET2, 0, &tables::TX_TYPE_INTER_INV_SET2),
                _ => (
                    cdf::INTER_TX_TYPE_SET3,
                    sqr,
                    &tables::TX_TYPE_INTER_INV_SET3,
                ),
            };
            idx(inverse, self.read(table, index))
        } else {
            let dir = if b.use_filter_intra {
                idx(&tables::FILTER_INTRA_MODE_TO_INTRA_DIR, b.filter_intra_mode)
            } else {
                b.y_mode
            };
            let (table, inverse): (_, &[u8]) = if set == 1 {
                (cdf::INTRA_TX_TYPE_SET1, &tables::TX_TYPE_INTRA_INV_SET1)
            } else {
                (cdf::INTRA_TX_TYPE_SET2, &tables::TX_TYPE_INTRA_INV_SET2)
            };
            idx(inverse, self.read(table, sqr * 13 + dir))
        };
        self.keep_tx_type(block, tx_type);
    }

    /// Sets `TxTypes` over a luma transform block.
    pub(crate) fn keep_tx_type(&mut self, block: &TxBlock, tx_type: usize) {
        let (w4, h4) = (tx_width(block.tx) >> 2, tx_height(block.tx) >> 2);
        let value = tx_type as u8;
        self.to
            .mi
            .each(block.x >> 2, block.y >> 2, w4, h4, |m| m.tx_type = value);
    }

    /// `compute_tx_type( plane, txSz, blockX, blockY )`.
    pub(crate) fn compute_tx_type(&self, b: &Block, block: &TxBlock) -> usize {
        let sqr_up = idx(&tables::TX_SIZE_SQR_UP, block.tx);
        if b.lossless || sqr_up > tx::T32X32 {
            return txtype::DCT_DCT;
        }
        let (x4, y4) = (block.x >> 2, block.y >> 2);
        if block.plane == 0 {
            return usize::from(self.mi(y4, x4).tx_type);
        }
        let set = self.tx_set(b, block.tx);
        let (tx_type, in_set) = if b.is_inter {
            let x4 = b.col.max(x4 << self.f.sub_x);
            let y4 = b.row.max(y4 << self.f.sub_y);
            let tx_type = usize::from(self.mi(y4, x4).tx_type);
            (
                tx_type,
                at(&tables::TX_TYPE_IN_SET_INTER, set * 16 + tx_type),
            )
        } else {
            let tx_type = idx(&tables::MODE_TO_TXFM, b.uv_mode);
            (
                tx_type,
                at(&tables::TX_TYPE_IN_SET_INTRA, set * 16 + tx_type),
            )
        };
        if in_set == 0 {
            return txtype::DCT_DCT;
        }
        tx_type
    }
}
