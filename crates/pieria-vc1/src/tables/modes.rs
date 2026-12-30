//! The macroblock mode and motion vector block pattern code tables (clauses 11.1 and 11.4).
//!
//! Written by `extract.py` from SMPTE ST 421:2013's tables; not edited by hand.

/// 4-MV block pattern table 0 (table 116): the codewords by symbol.
pub(crate) const FOUR_MV_BP0_CODES: [u16; 16] =
    [14, 58, 59, 25, 12, 26, 15, 15, 13, 24, 27, 0, 28, 1, 2, 2];

/// Table 116's codeword lengths.
pub(crate) const FOUR_MV_BP0_LENS: [u8; 16] = [5, 6, 6, 5, 5, 5, 5, 4, 5, 5, 5, 3, 5, 3, 3, 2];

/// 4-MV block pattern table 1 (table 117): the codewords by symbol.
pub(crate) const FOUR_MV_BP1_CODES: [u16; 16] =
    [8, 18, 19, 4, 20, 5, 30, 11, 21, 31, 6, 12, 7, 13, 14, 0];

/// Table 117's codeword lengths.
pub(crate) const FOUR_MV_BP1_LENS: [u8; 16] = [4, 5, 5, 4, 5, 4, 5, 4, 5, 5, 4, 4, 4, 4, 4, 2];

/// 4-MV block pattern table 2 (table 118): the codewords by symbol.
pub(crate) const FOUR_MV_BP2_CODES: [u16; 16] =
    [15, 6, 7, 2, 8, 3, 28, 9, 10, 29, 4, 11, 5, 12, 13, 0];

/// Table 118's codeword lengths.
pub(crate) const FOUR_MV_BP2_LENS: [u8; 16] = [4, 4, 4, 4, 4, 4, 5, 4, 4, 5, 4, 4, 4, 4, 4, 3];

/// 4-MV block pattern table 3 (table 119): the codewords by symbol.
pub(crate) const FOUR_MV_BP3_CODES: [u16; 16] =
    [0, 11, 12, 4, 13, 5, 30, 16, 14, 31, 6, 17, 7, 18, 19, 10];

/// Table 119's codeword lengths.
pub(crate) const FOUR_MV_BP3_LENS: [u8; 16] = [2, 4, 4, 4, 4, 4, 5, 5, 4, 5, 4, 5, 4, 5, 5, 4];

/// 2-MV block pattern table 0 (table 120), by top × 2 + bottom.
pub(crate) const TWO_MV_BP0_CODES: [u16; 4] = [2, 1, 0, 3];

/// Its lengths.
pub(crate) const TWO_MV_BP0_LENS: [u8; 4] = [2, 2, 2, 2];

/// 2-MV block pattern table 1 (table 121), by top × 2 + bottom.
pub(crate) const TWO_MV_BP1_CODES: [u16; 4] = [1, 0, 2, 3];

/// Its lengths.
pub(crate) const TWO_MV_BP1_LENS: [u8; 4] = [1, 2, 3, 3];

/// 2-MV block pattern table 2 (table 122), by top × 2 + bottom.
pub(crate) const TWO_MV_BP2_CODES: [u16; 4] = [2, 0, 3, 1];

/// Its lengths.
pub(crate) const TWO_MV_BP2_LENS: [u8; 4] = [3, 2, 3, 1];

/// 2-MV block pattern table 3 (table 123), by top × 2 + bottom.
pub(crate) const TWO_MV_BP3_CODES: [u16; 4] = [1, 3, 2, 0];

/// Its lengths.
pub(crate) const TWO_MV_BP3_LENS: [u8; 4] = [1, 3, 3, 2];

/// Field picture mixed-MV macroblock mode table 0 (table 144): the codewords by symbol.
pub(crate) const MB_MODE_MIXED0_CODES: [u16; 8] = [16, 17, 3, 3, 0, 5, 9, 2];

/// Table 144's codeword lengths.
pub(crate) const MB_MODE_MIXED0_LENS: [u8; 8] = [6, 6, 2, 3, 2, 4, 5, 2];

/// Field picture mixed-MV macroblock mode table 1 (table 145): the codewords by symbol.
pub(crate) const MB_MODE_MIXED1_CODES: [u16; 8] = [8, 9, 3, 6, 7, 0, 5, 2];

/// Table 145's codeword lengths.
pub(crate) const MB_MODE_MIXED1_LENS: [u8; 8] = [5, 5, 3, 3, 3, 2, 4, 2];

/// Field picture mixed-MV macroblock mode table 2 (table 146): the codewords by symbol.
pub(crate) const MB_MODE_MIXED2_CODES: [u16; 8] = [16, 17, 5, 3, 0, 3, 9, 2];

/// Table 146's codeword lengths.
pub(crate) const MB_MODE_MIXED2_LENS: [u8; 8] = [6, 6, 4, 3, 2, 2, 5, 2];

/// Field picture mixed-MV macroblock mode table 3 (table 147): the codewords by symbol.
pub(crate) const MB_MODE_MIXED3_CODES: [u16; 8] = [56, 57, 15, 4, 5, 6, 29, 0];

/// Table 147's codeword lengths.
pub(crate) const MB_MODE_MIXED3_LENS: [u8; 8] = [6, 6, 4, 3, 3, 3, 5, 1];

/// Field picture mixed-MV macroblock mode table 4 (table 148): the codewords by symbol.
pub(crate) const MB_MODE_MIXED4_CODES: [u16; 8] = [52, 53, 27, 14, 15, 2, 12, 0];

/// Table 148's codeword lengths.
pub(crate) const MB_MODE_MIXED4_LENS: [u8; 8] = [6, 6, 5, 4, 4, 2, 4, 1];

/// Field picture mixed-MV macroblock mode table 5 (table 149): the codewords by symbol.
pub(crate) const MB_MODE_MIXED5_CODES: [u16; 8] = [56, 57, 29, 5, 6, 0, 15, 4];

/// Table 149's codeword lengths.
pub(crate) const MB_MODE_MIXED5_LENS: [u8; 8] = [6, 6, 5, 3, 3, 1, 4, 3];

/// Field picture mixed-MV macroblock mode table 6 (table 150): the codewords by symbol.
pub(crate) const MB_MODE_MIXED6_CODES: [u16; 8] = [16, 17, 6, 7, 0, 1, 9, 5];

/// Table 150's codeword lengths.
pub(crate) const MB_MODE_MIXED6_LENS: [u8; 8] = [5, 5, 3, 3, 2, 2, 4, 3];

/// Field picture mixed-MV macroblock mode table 7 (table 151): the codewords by symbol.
pub(crate) const MB_MODE_MIXED7_CODES: [u16; 8] = [56, 57, 0, 5, 6, 29, 4, 15];

/// Table 151's codeword lengths.
pub(crate) const MB_MODE_MIXED7_LENS: [u8; 8] = [6, 6, 1, 3, 3, 5, 3, 4];

/// Field picture 1-MV macroblock mode table 0 (table 152): the codewords by symbol.
pub(crate) const MB_MODE_ONE0_CODES: [u16; 6] = [0, 1, 1, 1, 1, 1];

/// Table 152's codeword lengths.
pub(crate) const MB_MODE_ONE0_LENS: [u8; 6] = [5, 5, 1, 3, 2, 4];

/// Field picture 1-MV macroblock mode table 1 (table 153): the codewords by symbol.
pub(crate) const MB_MODE_ONE1_CODES: [u16; 6] = [0, 1, 1, 1, 1, 1];

/// Table 153's codeword lengths.
pub(crate) const MB_MODE_ONE1_LENS: [u8; 6] = [5, 5, 1, 2, 3, 4];

/// Field picture 1-MV macroblock mode table 2 (table 154): the codewords by symbol.
pub(crate) const MB_MODE_ONE2_CODES: [u16; 6] = [16, 17, 3, 0, 9, 5];

/// Table 154's codeword lengths.
pub(crate) const MB_MODE_ONE2_LENS: [u8; 6] = [5, 5, 2, 1, 4, 3];

/// Field picture 1-MV macroblock mode table 3 (table 155): the codewords by symbol.
pub(crate) const MB_MODE_ONE3_CODES: [u16; 6] = [20, 21, 3, 11, 0, 4];

/// Table 155's codeword lengths.
pub(crate) const MB_MODE_ONE3_LENS: [u8; 6] = [5, 5, 2, 4, 1, 3];

/// Field picture 1-MV macroblock mode table 4 (table 156): the codewords by symbol.
pub(crate) const MB_MODE_ONE4_CODES: [u16; 6] = [4, 5, 2, 3, 3, 0];

/// Table 156's codeword lengths.
pub(crate) const MB_MODE_ONE4_LENS: [u8; 6] = [4, 4, 2, 3, 2, 2];

/// Field picture 1-MV macroblock mode table 5 (table 157): the codewords by symbol.
pub(crate) const MB_MODE_ONE5_CODES: [u16; 6] = [4, 5, 3, 2, 0, 3];

/// Table 157's codeword lengths.
pub(crate) const MB_MODE_ONE5_LENS: [u8; 6] = [4, 4, 3, 2, 2, 2];

/// Field picture 1-MV macroblock mode table 6 (table 158): the codewords by symbol.
pub(crate) const MB_MODE_ONE6_CODES: [u16; 6] = [0, 1, 1, 1, 1, 1];

/// Table 158's codeword lengths.
pub(crate) const MB_MODE_ONE6_LENS: [u8; 6] = [5, 5, 3, 4, 1, 2];

/// Field picture 1-MV macroblock mode table 7 (table 159): the codewords by symbol.
pub(crate) const MB_MODE_ONE7_CODES: [u16; 6] = [16, 17, 9, 5, 3, 0];

/// Table 159's codeword lengths.
pub(crate) const MB_MODE_ONE7_LENS: [u8; 6] = [5, 5, 4, 3, 2, 1];

/// Interlaced frame 4-MV macroblock mode table 0 (table 160), in the rows' order.
pub(crate) const FRAME_MODE_FOUR0_CODES: [u16; 15] =
    [22, 17, 0, 47, 32, 10, 1, 3, 67, 133, 132, 92, 19, 93, 18];

/// Its lengths.
pub(crate) const FRAME_MODE_FOUR0_LENS: [u8; 15] = [5, 5, 2, 6, 6, 4, 2, 2, 7, 8, 8, 7, 5, 7, 5];

/// Interlaced frame 4-MV macroblock mode table 1 (table 161), in the rows' order.
pub(crate) const FRAME_MODE_FOUR1_CODES: [u16; 15] =
    [3, 45, 0, 7, 23, 6, 1, 2, 10, 39, 44, 8, 18, 77, 76];

/// Its lengths.
pub(crate) const FRAME_MODE_FOUR1_LENS: [u8; 15] = [3, 6, 3, 3, 5, 3, 3, 3, 4, 6, 6, 4, 5, 7, 7];

/// Interlaced frame 4-MV macroblock mode table 2 (table 162), in the rows' order.
pub(crate) const FRAME_MODE_FOUR2_CODES: [u16; 15] =
    [15, 6, 28, 9, 41, 6, 2, 15, 14, 8, 40, 29, 0, 21, 11];

/// Its lengths.
pub(crate) const FRAME_MODE_FOUR2_LENS: [u8; 15] = [4, 3, 5, 5, 7, 4, 2, 5, 5, 5, 7, 5, 2, 6, 5];

/// Interlaced frame 4-MV macroblock mode table 3 (table 163), in the rows' order.
pub(crate) const FRAME_MODE_FOUR3_CODES: [u16; 15] = [
    7, 198, 1, 2, 193, 13, 25, 0, 97, 1599, 98, 398, 798, 192, 1598,
];

/// Its lengths.
pub(crate) const FRAME_MODE_FOUR3_LENS: [u8; 15] =
    [4, 9, 1, 3, 9, 5, 6, 2, 8, 12, 8, 10, 11, 9, 12];

/// Interlaced frame non-4-MV macroblock mode table 0 (table 164), in the rows' order.
pub(crate) const FRAME_MODE0_CODES: [u16; 9] = [9, 22, 0, 17, 16, 10, 1, 3, 23];

/// Its lengths.
pub(crate) const FRAME_MODE0_LENS: [u8; 9] = [4, 5, 2, 5, 5, 4, 2, 2, 5];

/// Interlaced frame non-4-MV macroblock mode table 1 (table 165), in the rows' order.
pub(crate) const FRAME_MODE1_CODES: [u16; 9] = [7, 0, 5, 2, 1, 1, 6, 3, 4];

/// Its lengths.
pub(crate) const FRAME_MODE1_LENS: [u8; 9] = [3, 4, 6, 2, 3, 2, 3, 5, 6];

/// Interlaced frame non-4-MV macroblock mode table 2 (table 166), in the rows' order.
pub(crate) const FRAME_MODE2_CODES: [u16; 9] = [1, 0, 10, 23, 44, 8, 3, 9, 45];

/// Its lengths.
pub(crate) const FRAME_MODE2_LENS: [u8; 9] = [2, 2, 4, 5, 6, 4, 2, 4, 6];

/// Interlaced frame non-4-MV macroblock mode table 3 (table 167), in the rows' order.
pub(crate) const FRAME_MODE3_CODES: [u16; 9] = [7, 97, 1, 2, 49, 13, 25, 0, 96];

/// Its lengths.
pub(crate) const FRAME_MODE3_LENS: [u8; 9] = [4, 8, 1, 3, 7, 5, 6, 2, 8];
