//! Fixed tables of ITU-T H.264 the decoding stages share: the scans, the quantisation tables,
//! and the coded block pattern mapping of CAVLC.

use crate::sample::Sample;

/// The zig-zag scan of a 4x4 block for frame macroblocks (table 8-13): the raster position,
/// `4 * row + column`, of each coefficient in the order the bitstream codes them.
pub(crate) const ZIGZAG_4X4: [u8; 16] = [0, 1, 4, 8, 5, 2, 3, 6, 9, 12, 13, 10, 7, 11, 14, 15];

/// The zig-zag scan of an 8x8 block for frame macroblocks (table 8-14): raster positions,
/// `8 * row + column`.
pub(crate) const ZIGZAG_8X8: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/// The field scan of a 4x4 block for field macroblocks (table 8-13), as [`ZIGZAG_4X4`].
pub(crate) const FIELD_4X4: [u8; 16] = [0, 4, 1, 8, 12, 5, 9, 13, 2, 6, 10, 14, 3, 7, 11, 15];

/// The field scan of an 8x8 block for field macroblocks (table 8-14), as [`ZIGZAG_8X8`].
pub(crate) const FIELD_8X8: [u8; 64] = [
    0, 8, 16, 1, 9, 24, 32, 17, 2, 25, 40, 48, 56, 33, 10, 3, 18, 41, 49, 57, 26, 11, 4, 19, 34,
    42, 50, 58, 27, 12, 5, 20, 35, 43, 51, 59, 28, 13, 6, 21, 36, 44, 52, 60, 29, 14, 22, 37, 45,
    53, 61, 30, 7, 15, 38, 46, 54, 62, 23, 31, 39, 47, 55, 63,
];

/// [`FIELD_8X8`] split as [`ZIGZAG_8X8_PARTS`] splits [`ZIGZAG_8X8`].
pub(crate) const FIELD_8X8_PARTS: [[u8; 16]; 4] = [
    [0, 9, 2, 56, 18, 26, 34, 27, 35, 28, 36, 29, 45, 7, 54, 39],
    [
        8, 24, 25, 33, 41, 11, 42, 12, 43, 13, 44, 14, 53, 15, 62, 47,
    ],
    [16, 32, 40, 10, 49, 4, 50, 5, 51, 6, 52, 22, 61, 38, 23, 55],
    [1, 17, 48, 3, 57, 19, 58, 20, 59, 21, 60, 37, 30, 46, 31, 63],
];

/// Coefficient positions in the order coded, for blocks read in that order: the identity.
pub(crate) const CODED_ORDER: [u8; 64] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25,
    26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49,
    50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 63,
];

/// The raster positions in an 8x8 block of each of the four interleaved 4x4 blocks CAVLC codes
/// it as: coefficient `i` of block `b` is `lumaLevel8x8[4 * i + b]` (7.3.5.3.2), at
/// [`ZIGZAG_8X8`]`[4 * i + b]`.
pub(crate) const ZIGZAG_8X8_PARTS: [[u8; 16]; 4] = [
    [0, 9, 17, 18, 12, 40, 27, 7, 35, 57, 29, 30, 58, 38, 53, 47],
    [1, 2, 24, 11, 19, 48, 20, 14, 42, 50, 22, 37, 59, 31, 60, 55],
    [8, 3, 32, 4, 26, 41, 13, 21, 49, 43, 15, 44, 52, 39, 61, 62],
    [16, 10, 25, 5, 33, 34, 6, 28, 56, 36, 23, 51, 45, 46, 54, 63],
];

/// `normAdjust4x4` (8-315): for `QP % 6`, the value at positions with both coordinates even,
/// both odd, and the rest.
const NORM_4X4: [[u16; 3]; 6] = [
    [10, 16, 13],
    [11, 18, 14],
    [13, 20, 16],
    [14, 23, 18],
    [16, 25, 20],
    [18, 29, 23],
];

/// `normAdjust8x8` (8-318): for `QP % 6`, the six values of `v`.
const NORM_8X8: [[u16; 6]; 6] = [
    [20, 18, 32, 19, 25, 24],
    [22, 19, 35, 21, 28, 26],
    [26, 23, 42, 24, 33, 31],
    [28, 25, 45, 26, 35, 33],
    [32, 28, 51, 30, 40, 38],
    [36, 32, 58, 34, 46, 43],
];

/// `normAdjust4x4(m, i, j)` at raster position `pos`.
pub(crate) fn norm_4x4(m: usize, pos: usize) -> u16 {
    let (i, j) = (pos / 4, pos % 4);
    let column = match (i % 2, j % 2) {
        (0, 0) => 0,
        (1, 1) => 1,
        _ => 2,
    };
    NORM_4X4
        .get(m)
        .and_then(|row| row.get(column))
        .copied()
        .unwrap_or(0)
}

/// `normAdjust8x8(m, i, j)` at raster position `pos`.
pub(crate) fn norm_8x8(m: usize, pos: usize) -> u16 {
    let (i, j) = (pos / 8, pos % 8);
    let column = if i % 4 == 0 && j % 4 == 0 {
        0
    } else if i % 2 == 1 && j % 2 == 1 {
        1
    } else if i % 4 == 2 && j % 4 == 2 {
        2
    } else if (i % 4 == 0 && j % 2 == 1) || (i % 2 == 1 && j % 4 == 0) {
        3
    } else if (i % 4 == 0 && j % 4 == 2) || (i % 4 == 2 && j % 4 == 0) {
        4
    } else {
        5
    };
    NORM_8X8
        .get(m)
        .and_then(|row| row.get(column))
        .copied()
        .unwrap_or(0)
}

/// `QPC` for `qPI` from 30 to 51 (table 8-15); below 30 it is `qPI` itself.
const CHROMA_QP: [u8; 22] = [
    29, 30, 31, 32, 32, 33, 34, 34, 35, 35, 36, 36, 37, 37, 37, 38, 38, 38, 39, 39, 39, 39,
];

/// The chroma QP for luma QP `qp` (0 to 51) and offset `offset` (−12 to 12) at 8 bits
/// (8.5.8 and table 8-15).
pub(crate) fn chroma_qp(qp: i32, offset: i32) -> u8 {
    let qpi = (qp + offset).clamp(0, 51);
    let qpi = u8::try_from(qpi).unwrap_or(0);
    match qpi.checked_sub(30) {
        Some(i) => CHROMA_QP.get(usize::from(i)).copied().unwrap_or(39),
        None => qpi,
    }
}

/// `QP'C` of a component of samples `S`, for `QP'Y` `qp` and the component's offset `offset`
/// (8.5.8): [`chroma_qp`] from `-QpBdOffsetC` on, plus `QpBdOffsetC`.
#[inline]
pub(crate) fn chroma_qp_at<S: Sample>(qp: u8, offset: i8) -> u8 {
    let (qp, offset) = (i32::from(qp), i32::from(offset));
    if S::QP_BD_OFFSET == 0 {
        return chroma_qp(qp, offset);
    }
    (chroma_qpc::<S>(qp - S::QP_BD_OFFSET, offset) + S::QP_BD_OFFSET) as u8
}

/// `QPC` for `QPY` `qp`, which above 8 bits both go below 0 (8.5.8), and the table's QPs below
/// 30 are the QP itself.
#[inline]
pub(crate) fn chroma_qpc<S: Sample>(qp: i32, offset: i32) -> i32 {
    let qpi = qp + offset;
    if qpi < 0 {
        return qpi.max(-S::QP_BD_OFFSET);
    }
    i32::from(chroma_qp(qpi, 0))
}

/// The coded block pattern of each `codeNum` of `coded_block_pattern` (table 9-4, chroma
/// formats 4:2:0 and 4:2:2): first for Intra_4x4 and Intra_8x8 macroblocks, then for inter.
pub(crate) const CBP_CODES: [[u8; 2]; 48] = [
    [47, 0],
    [31, 16],
    [15, 1],
    [0, 2],
    [23, 4],
    [27, 8],
    [29, 32],
    [30, 3],
    [7, 5],
    [11, 10],
    [13, 12],
    [14, 15],
    [39, 47],
    [43, 7],
    [45, 11],
    [46, 13],
    [16, 14],
    [3, 6],
    [5, 9],
    [10, 31],
    [12, 35],
    [19, 37],
    [21, 42],
    [26, 44],
    [28, 33],
    [35, 34],
    [37, 36],
    [42, 40],
    [44, 39],
    [1, 43],
    [2, 45],
    [4, 46],
    [8, 17],
    [17, 18],
    [18, 20],
    [20, 24],
    [24, 19],
    [6, 21],
    [9, 26],
    [22, 28],
    [25, 23],
    [32, 27],
    [33, 29],
    [34, 30],
    [36, 22],
    [40, 25],
    [38, 38],
    [41, 41],
];

/// The position of each 4x4 luma block (`luma4x4BlkIdx`, 6.4.3) in its macroblock, in 4x4
/// blocks across and down.
pub(crate) const BLOCK_XY: [(u8, u8); 16] = [
    (0, 0),
    (1, 0),
    (0, 1),
    (1, 1),
    (2, 0),
    (3, 0),
    (2, 1),
    (3, 1),
    (0, 2),
    (1, 2),
    (0, 3),
    (1, 3),
    (2, 2),
    (3, 2),
    (2, 3),
    (3, 3),
];

/// `luma4x4BlkIdx` of the 4x4 block at raster position `4 * y + x` of its macroblock: the
/// inverse of [`BLOCK_XY`].
pub(crate) const BLOCK_INDEX: [u8; 16] = [0, 1, 4, 5, 2, 3, 6, 7, 8, 9, 12, 13, 10, 11, 14, 15];

#[cfg(test)]
mod tests;
