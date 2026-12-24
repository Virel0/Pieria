//! The constants of the specification (3) the decoder names, and the sizes that follow from a
//! block or transform size.

use pieria_av1_tables::{
    MI_HEIGHT_LOG2, MI_WIDTH_LOG2, NUM_4X4_BLOCKS_HIGH, NUM_4X4_BLOCKS_WIDE, SUBSAMPLED_SIZE,
    TX_HEIGHT, TX_HEIGHT_LOG2, TX_WIDTH, TX_WIDTH_LOG2,
};

use crate::util::idx;

/// Block sizes (`BLOCK_4X4` to `BLOCK_64X16`), as the specification numbers them.
pub(crate) mod block {
    pub(crate) const B4X4: usize = 0;
    pub(crate) const B8X8: usize = 3;
    pub(crate) const B32X32: usize = 9;
    pub(crate) const B64X64: usize = 12;
    pub(crate) const B128X128: usize = 15;
    pub(crate) const INVALID: usize = 22;
}

/// Partition types.
pub(crate) mod partition {
    pub(crate) const NONE: usize = 0;
    pub(crate) const HORZ: usize = 1;
    pub(crate) const VERT: usize = 2;
    pub(crate) const SPLIT: usize = 3;
    pub(crate) const HORZ_A: usize = 4;
    pub(crate) const HORZ_B: usize = 5;
    pub(crate) const VERT_A: usize = 6;
    pub(crate) const VERT_B: usize = 7;
    pub(crate) const HORZ_4: usize = 8;
    pub(crate) const VERT_4: usize = 9;
}

/// Intra prediction modes.
pub(crate) mod mode {
    pub(crate) const DC: usize = 0;
    pub(crate) const V: usize = 1;
    pub(crate) const H: usize = 2;
    pub(crate) const D67: usize = 8;
    pub(crate) const SMOOTH: usize = 9;
    pub(crate) const SMOOTH_V: usize = 10;
    pub(crate) const SMOOTH_H: usize = 11;
    pub(crate) const UV_CFL: usize = 13;

    /// `is_directional_mode( mode )`.
    pub(crate) fn directional(mode: usize) -> bool {
        (V..=D67).contains(&mode)
    }
}

/// Transform sizes.
pub(crate) mod tx {
    pub(crate) const T4X4: usize = 0;
    pub(crate) const T8X8: usize = 1;
    pub(crate) const T16X16: usize = 2;
    pub(crate) const T32X32: usize = 3;
    pub(crate) const T64X64: usize = 4;
    pub(crate) const T16X32: usize = 9;
    pub(crate) const T32X16: usize = 10;
    pub(crate) const T32X64: usize = 11;
    pub(crate) const T64X32: usize = 12;
    pub(crate) const T16X64: usize = 17;
    pub(crate) const T64X16: usize = 18;
    pub(crate) const SIZES_ALL: usize = 19;
}

/// Transform types.
pub(crate) mod txtype {
    pub(crate) const DCT_DCT: usize = 0;
    pub(crate) const ADST_DCT: usize = 1;
    pub(crate) const DCT_ADST: usize = 2;
    pub(crate) const ADST_ADST: usize = 3;
    pub(crate) const FLIPADST_DCT: usize = 4;
    pub(crate) const DCT_FLIPADST: usize = 5;
    pub(crate) const FLIPADST_FLIPADST: usize = 6;
    pub(crate) const ADST_FLIPADST: usize = 7;
    pub(crate) const FLIPADST_ADST: usize = 8;
    pub(crate) const IDTX: usize = 9;
    pub(crate) const V_DCT: usize = 10;
    pub(crate) const H_DCT: usize = 11;
    pub(crate) const V_ADST: usize = 12;
    pub(crate) const H_ADST: usize = 13;
    pub(crate) const V_FLIPADST: usize = 14;
    pub(crate) const H_FLIPADST: usize = 15;
}

/// The modes of inter blocks, which follow the intra modes in `YMode`.
pub(crate) mod imode {
    pub(crate) const NEARESTMV: usize = 14;
    pub(crate) const NEARMV: usize = 15;
    pub(crate) const GLOBALMV: usize = 16;
    pub(crate) const NEWMV: usize = 17;
    pub(crate) const NEAREST_NEARESTMV: usize = 18;
    pub(crate) const NEAR_NEARMV: usize = 19;
    pub(crate) const NEAREST_NEWMV: usize = 20;
    pub(crate) const NEW_NEARESTMV: usize = 21;
    pub(crate) const NEAR_NEWMV: usize = 22;
    pub(crate) const NEW_NEARMV: usize = 23;
    pub(crate) const GLOBAL_GLOBALMV: usize = 24;
    pub(crate) const NEW_NEWMV: usize = 25;
}

/// Reference frames: `NONE` is -1, `INTRA_FRAME` 0, `LAST_FRAME` 1 to `ALTREF_FRAME` 7.
pub(crate) mod refs {
    pub(crate) const NONE: i8 = -1;
    pub(crate) const INTRA: i8 = 0;
    pub(crate) const LAST: i8 = 1;
    pub(crate) const LAST2: i8 = 2;
    pub(crate) const LAST3: i8 = 3;
    pub(crate) const GOLDEN: i8 = 4;
    pub(crate) const BWDREF: i8 = 5;
    pub(crate) const ALTREF2: i8 = 6;
    pub(crate) const ALTREF: i8 = 7;
}

/// Segmentation features (`SEG_LVL_*`).
pub(crate) mod seg {
    pub(crate) const ALT_Q: usize = 0;
    pub(crate) const REF_FRAME: usize = 5;
    pub(crate) const SKIP: usize = 6;
    pub(crate) const GLOBALMV: usize = 7;
}

/// `TX_MODE_SELECT`, the `TxMode` in which blocks choose their transform size.
pub(crate) const TX_MODE_SELECT: u8 = 2;
/// `MAX_LOOP_FILTER`.
pub(crate) const MAX_LOOP_FILTER: i32 = 63;
/// `FRAME_LF_COUNT`.
pub(crate) const FRAME_LF_COUNT: usize = 4;

/// `Num_4x4_Blocks_Wide[ size ]`.
#[inline]
pub(crate) fn bw4(size: usize) -> usize {
    idx(&NUM_4X4_BLOCKS_WIDE, size)
}

/// `Num_4x4_Blocks_High[ size ]`.
#[inline]
pub(crate) fn bh4(size: usize) -> usize {
    idx(&NUM_4X4_BLOCKS_HIGH, size)
}

/// `Block_Width[ size ]`.
#[inline]
pub(crate) fn block_width(size: usize) -> usize {
    4 * bw4(size)
}

/// `Block_Height[ size ]`.
#[inline]
pub(crate) fn block_height(size: usize) -> usize {
    4 * bh4(size)
}

/// `Mi_Width_Log2[ size ]`.
#[inline]
pub(crate) fn mi_width_log2(size: usize) -> usize {
    idx(&MI_WIDTH_LOG2, size)
}

/// `Mi_Height_Log2[ size ]`.
#[inline]
pub(crate) fn mi_height_log2(size: usize) -> usize {
    idx(&MI_HEIGHT_LOG2, size)
}

/// `Subsampled_Size[ size ][ sub_x ][ sub_y ]`.
#[inline]
pub(crate) fn subsampled_size(size: usize, sub_x: usize, sub_y: usize) -> usize {
    idx(&SUBSAMPLED_SIZE, size * 4 + sub_x * 2 + sub_y)
}

/// `Tx_Width[ tx ]`.
#[inline]
pub(crate) fn tx_width(tx: usize) -> usize {
    idx(&TX_WIDTH, tx)
}

/// `Tx_Height[ tx ]`.
#[inline]
pub(crate) fn tx_height(tx: usize) -> usize {
    idx(&TX_HEIGHT, tx)
}

/// `Tx_Width_Log2[ tx ]`.
#[inline]
pub(crate) fn tx_width_log2(tx: usize) -> usize {
    idx(&TX_WIDTH_LOG2, tx)
}

/// `Tx_Height_Log2[ tx ]`.
#[inline]
pub(crate) fn tx_height_log2(tx: usize) -> usize {
    idx(&TX_HEIGHT_LOG2, tx)
}

/// `find_tx_size( w, h )`: the transform size `w` across and `h` down (5.11.36).
pub(crate) fn find_tx_size(w: usize, h: usize) -> usize {
    (0..tx::SIZES_ALL)
        .find(|&t| tx_width(t) == w && tx_height(t) == h)
        .unwrap_or(tx::T4X4)
}
