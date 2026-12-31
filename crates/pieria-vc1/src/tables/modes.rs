//! The macroblock mode and motion vector block pattern code tables (clauses 11.1 and 11.4).
//!
//! Written by `extract.py` from SMPTE ST 421:2013's tables; not edited by hand.

/// 4-MV block pattern table 0 (table 116): the codewords by symbol.
pub(crate) const FOUR_MV_BP0_CODES: [u32; 16] =
    [14, 58, 59, 25, 12, 26, 15, 15, 13, 24, 27, 0, 28, 1, 2, 2];

/// Table 116's codeword lengths.
pub(crate) const FOUR_MV_BP0_LENS: [u8; 16] = [5, 6, 6, 5, 5, 5, 5, 4, 5, 5, 5, 3, 5, 3, 3, 2];

/// 4-MV block pattern table 1 (table 117): the codewords by symbol.
pub(crate) const FOUR_MV_BP1_CODES: [u32; 16] =
    [8, 18, 19, 4, 20, 5, 30, 11, 21, 31, 6, 12, 7, 13, 14, 0];

/// Table 117's codeword lengths.
pub(crate) const FOUR_MV_BP1_LENS: [u8; 16] = [4, 5, 5, 4, 5, 4, 5, 4, 5, 5, 4, 4, 4, 4, 4, 2];

/// 4-MV block pattern table 2 (table 118): the codewords by symbol.
pub(crate) const FOUR_MV_BP2_CODES: [u32; 16] =
    [15, 6, 7, 2, 8, 3, 28, 9, 10, 29, 4, 11, 5, 12, 13, 0];

/// Table 118's codeword lengths.
pub(crate) const FOUR_MV_BP2_LENS: [u8; 16] = [4, 4, 4, 4, 4, 4, 5, 4, 4, 5, 4, 4, 4, 4, 4, 3];

/// 4-MV block pattern table 3 (table 119): the codewords by symbol.
pub(crate) const FOUR_MV_BP3_CODES: [u32; 16] =
    [0, 11, 12, 4, 13, 5, 30, 16, 14, 31, 6, 17, 7, 18, 19, 10];

/// Table 119's codeword lengths.
pub(crate) const FOUR_MV_BP3_LENS: [u8; 16] = [2, 4, 4, 4, 4, 4, 5, 5, 4, 5, 4, 5, 4, 5, 5, 4];

/// 2-MV block pattern table 0 (table 120), by top × 2 + bottom.
pub(crate) const TWO_MV_BP0_CODES: [u32; 4] = [2, 1, 0, 3];

/// Its lengths.
pub(crate) const TWO_MV_BP0_LENS: [u8; 4] = [2, 2, 2, 2];

/// 2-MV block pattern table 1 (table 121), by top × 2 + bottom.
pub(crate) const TWO_MV_BP1_CODES: [u32; 4] = [1, 0, 2, 3];

/// Its lengths.
pub(crate) const TWO_MV_BP1_LENS: [u8; 4] = [1, 2, 3, 3];

/// 2-MV block pattern table 2 (table 122), by top × 2 + bottom.
pub(crate) const TWO_MV_BP2_CODES: [u32; 4] = [2, 0, 3, 1];

/// Its lengths.
pub(crate) const TWO_MV_BP2_LENS: [u8; 4] = [3, 2, 3, 1];

/// 2-MV block pattern table 3 (table 123), by top × 2 + bottom.
pub(crate) const TWO_MV_BP3_CODES: [u32; 4] = [1, 3, 2, 0];

/// Its lengths.
pub(crate) const TWO_MV_BP3_LENS: [u8; 4] = [1, 3, 3, 2];

/// Interlaced frame 4-MV macroblock mode table 0 (table 160), in the rows' order.
pub(crate) const FRAME_MODE_FOUR0_CODES: [u32; 15] =
    [22, 17, 0, 47, 32, 10, 1, 3, 67, 133, 132, 92, 19, 93, 18];

/// Its lengths.
pub(crate) const FRAME_MODE_FOUR0_LENS: [u8; 15] = [5, 5, 2, 6, 6, 4, 2, 2, 7, 8, 8, 7, 5, 7, 5];

/// Interlaced frame 4-MV macroblock mode table 1 (table 161), in the rows' order.
pub(crate) const FRAME_MODE_FOUR1_CODES: [u32; 15] =
    [3, 45, 0, 7, 23, 6, 1, 2, 10, 39, 44, 8, 18, 77, 76];

/// Its lengths.
pub(crate) const FRAME_MODE_FOUR1_LENS: [u8; 15] = [3, 6, 3, 3, 5, 3, 3, 3, 4, 6, 6, 4, 5, 7, 7];

/// Interlaced frame 4-MV macroblock mode table 2 (table 162), in the rows' order.
pub(crate) const FRAME_MODE_FOUR2_CODES: [u32; 15] =
    [15, 6, 28, 9, 41, 6, 2, 15, 14, 8, 40, 29, 0, 21, 11];

/// Its lengths.
pub(crate) const FRAME_MODE_FOUR2_LENS: [u8; 15] = [4, 3, 5, 5, 7, 4, 2, 5, 5, 5, 7, 5, 2, 6, 5];

/// Interlaced frame 4-MV macroblock mode table 3 (table 163), in the rows' order.
pub(crate) const FRAME_MODE_FOUR3_CODES: [u32; 15] = [
    7, 198, 1, 2, 193, 13, 25, 0, 97, 1599, 98, 398, 798, 192, 1598,
];

/// Its lengths.
pub(crate) const FRAME_MODE_FOUR3_LENS: [u8; 15] =
    [4, 9, 1, 3, 9, 5, 6, 2, 8, 12, 8, 10, 11, 9, 12];

/// Interlaced frame non-4-MV macroblock mode table 0 (table 164), in the rows' order.
pub(crate) const FRAME_MODE0_CODES: [u32; 9] = [9, 22, 0, 17, 16, 10, 1, 3, 23];

/// Its lengths.
pub(crate) const FRAME_MODE0_LENS: [u8; 9] = [4, 5, 2, 5, 5, 4, 2, 2, 5];

/// Interlaced frame non-4-MV macroblock mode table 1 (table 165), in the rows' order.
pub(crate) const FRAME_MODE1_CODES: [u32; 9] = [7, 0, 5, 2, 1, 1, 6, 3, 4];

/// Its lengths.
pub(crate) const FRAME_MODE1_LENS: [u8; 9] = [3, 4, 6, 2, 3, 2, 3, 5, 6];

/// Interlaced frame non-4-MV macroblock mode table 2 (table 166), in the rows' order.
pub(crate) const FRAME_MODE2_CODES: [u32; 9] = [1, 0, 10, 23, 44, 8, 3, 9, 45];

/// Its lengths.
pub(crate) const FRAME_MODE2_LENS: [u8; 9] = [2, 2, 4, 5, 6, 4, 2, 4, 6];

/// Interlaced frame non-4-MV macroblock mode table 3 (table 167), in the rows' order.
pub(crate) const FRAME_MODE3_CODES: [u32; 9] = [7, 97, 1, 2, 49, 13, 25, 0, 96];

/// Its lengths.
pub(crate) const FRAME_MODE3_LENS: [u8; 9] = [4, 8, 1, 3, 7, 5, 6, 2, 8];
