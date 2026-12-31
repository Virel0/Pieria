//! The macroblock mode code tables of interlaced field pictures (clause 11.4.1 and 11.4.2).
//!
//! Written by `extract.py` from SMPTE ST 421:2013's tables; not edited by hand.

/// Field picture Mixed-MV macroblock mode table 0 (table 144), by `MBMODE`.
pub(crate) const FIELD_MODE_MIXED0_CODES: [u32; 8] = [16, 17, 3, 3, 0, 5, 9, 2];

/// Its lengths.
pub(crate) const FIELD_MODE_MIXED0_LENS: [u8; 8] = [6, 6, 2, 3, 2, 4, 5, 2];

/// Field picture Mixed-MV macroblock mode table 1 (table 145), by `MBMODE`.
pub(crate) const FIELD_MODE_MIXED1_CODES: [u32; 8] = [8, 9, 3, 6, 7, 0, 5, 2];

/// Its lengths.
pub(crate) const FIELD_MODE_MIXED1_LENS: [u8; 8] = [5, 5, 3, 3, 3, 2, 4, 2];

/// Field picture Mixed-MV macroblock mode table 2 (table 146), by `MBMODE`.
pub(crate) const FIELD_MODE_MIXED2_CODES: [u32; 8] = [16, 17, 5, 3, 0, 3, 9, 2];

/// Its lengths.
pub(crate) const FIELD_MODE_MIXED2_LENS: [u8; 8] = [6, 6, 4, 3, 2, 2, 5, 2];

/// Field picture Mixed-MV macroblock mode table 3 (table 147), by `MBMODE`.
pub(crate) const FIELD_MODE_MIXED3_CODES: [u32; 8] = [56, 57, 15, 4, 5, 6, 29, 0];

/// Its lengths.
pub(crate) const FIELD_MODE_MIXED3_LENS: [u8; 8] = [6, 6, 4, 3, 3, 3, 5, 1];

/// Field picture Mixed-MV macroblock mode table 4 (table 148), by `MBMODE`.
pub(crate) const FIELD_MODE_MIXED4_CODES: [u32; 8] = [52, 53, 27, 14, 15, 2, 12, 0];

/// Its lengths.
pub(crate) const FIELD_MODE_MIXED4_LENS: [u8; 8] = [6, 6, 5, 4, 4, 2, 4, 1];

/// Field picture Mixed-MV macroblock mode table 5 (table 149), by `MBMODE`.
pub(crate) const FIELD_MODE_MIXED5_CODES: [u32; 8] = [56, 57, 29, 5, 6, 0, 15, 4];

/// Its lengths.
pub(crate) const FIELD_MODE_MIXED5_LENS: [u8; 8] = [6, 6, 5, 3, 3, 1, 4, 3];

/// Field picture Mixed-MV macroblock mode table 6 (table 150), by `MBMODE`.
pub(crate) const FIELD_MODE_MIXED6_CODES: [u32; 8] = [16, 17, 6, 7, 0, 1, 9, 5];

/// Its lengths.
pub(crate) const FIELD_MODE_MIXED6_LENS: [u8; 8] = [5, 5, 3, 3, 2, 2, 4, 3];

/// Field picture Mixed-MV macroblock mode table 7 (table 151), by `MBMODE`.
pub(crate) const FIELD_MODE_MIXED7_CODES: [u32; 8] = [56, 57, 0, 5, 6, 29, 4, 15];

/// Its lengths.
pub(crate) const FIELD_MODE_MIXED7_LENS: [u8; 8] = [6, 6, 1, 3, 3, 5, 3, 4];

/// Field picture 1-MV macroblock mode table 0 (table 152), by `MBMODE`.
pub(crate) const FIELD_MODE0_CODES: [u32; 6] = [0, 1, 1, 1, 1, 1];

/// Its lengths.
pub(crate) const FIELD_MODE0_LENS: [u8; 6] = [5, 5, 1, 3, 2, 4];

/// Field picture 1-MV macroblock mode table 1 (table 153), by `MBMODE`.
pub(crate) const FIELD_MODE1_CODES: [u32; 6] = [0, 1, 1, 1, 1, 1];

/// Its lengths.
pub(crate) const FIELD_MODE1_LENS: [u8; 6] = [5, 5, 1, 2, 3, 4];

/// Field picture 1-MV macroblock mode table 2 (table 154), by `MBMODE`.
pub(crate) const FIELD_MODE2_CODES: [u32; 6] = [16, 17, 3, 0, 9, 5];

/// Its lengths.
pub(crate) const FIELD_MODE2_LENS: [u8; 6] = [5, 5, 2, 1, 4, 3];

/// Field picture 1-MV macroblock mode table 3 (table 155), by `MBMODE`.
pub(crate) const FIELD_MODE3_CODES: [u32; 6] = [20, 21, 3, 11, 0, 4];

/// Its lengths.
pub(crate) const FIELD_MODE3_LENS: [u8; 6] = [5, 5, 2, 4, 1, 3];

/// Field picture 1-MV macroblock mode table 4 (table 156), by `MBMODE`.
pub(crate) const FIELD_MODE4_CODES: [u32; 6] = [4, 5, 2, 3, 3, 0];

/// Its lengths.
pub(crate) const FIELD_MODE4_LENS: [u8; 6] = [4, 4, 2, 3, 2, 2];

/// Field picture 1-MV macroblock mode table 5 (table 157), by `MBMODE`.
pub(crate) const FIELD_MODE5_CODES: [u32; 6] = [4, 5, 3, 2, 0, 3];

/// Its lengths.
pub(crate) const FIELD_MODE5_LENS: [u8; 6] = [4, 4, 3, 2, 2, 2];

/// Field picture 1-MV macroblock mode table 6 (table 158), by `MBMODE`.
pub(crate) const FIELD_MODE6_CODES: [u32; 6] = [0, 1, 1, 1, 1, 1];

/// Its lengths.
pub(crate) const FIELD_MODE6_LENS: [u8; 6] = [5, 5, 3, 4, 1, 2];

/// Field picture 1-MV macroblock mode table 7 (table 159), by `MBMODE`.
pub(crate) const FIELD_MODE7_CODES: [u32; 6] = [16, 17, 9, 5, 3, 0];

/// Its lengths.
pub(crate) const FIELD_MODE7_LENS: [u8; 6] = [5, 5, 4, 3, 2, 1];
