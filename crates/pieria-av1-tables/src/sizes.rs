//! Block and transform sizes and what follows from them (9.3 and the syntax sections).
//!
//! Copied from the AV1 specification's text by `extract.py`: run the script rather
//! than edit this file by hand.
//!
//! Source: AV1 Bitstream & Decoding Process Specification, version 1.0.0 with errata 1
//! (AOMediaCodec/av1-spec, tag v1.0.0-errata1), (c) The Alliance for Open Media.

/// `Mi_Width_Log2`[22].
pub const MI_WIDTH_LOG2: [u8; 22] = [
    0, 0, 1, 1, 1, 2, 2, 2, 3, 3, 3, 4, 4, 4, 5, 5, 0, 2, 1, 3, 2, 4,
];

/// `Mi_Height_Log2`[22].
pub const MI_HEIGHT_LOG2: [u8; 22] = [
    0, 1, 0, 1, 2, 1, 2, 3, 2, 3, 4, 3, 4, 5, 4, 5, 2, 0, 3, 1, 4, 2,
];

/// `Num_4x4_Blocks_Wide`[22].
pub const NUM_4X4_BLOCKS_WIDE: [u8; 22] = [
    1, 1, 2, 2, 2, 4, 4, 4, 8, 8, 8, 16, 16, 16, 32, 32, 1, 4, 2, 8, 4, 16,
];

/// `Num_4x4_Blocks_High`[22].
pub const NUM_4X4_BLOCKS_HIGH: [u8; 22] = [
    1, 2, 1, 2, 4, 2, 4, 8, 4, 8, 16, 8, 16, 32, 16, 32, 4, 1, 8, 2, 16, 4,
];

/// `Size_Group`[22].
pub const SIZE_GROUP: [u8; 22] = [
    0, 0, 0, 1, 1, 1, 2, 2, 2, 3, 3, 3, 3, 3, 3, 3, 0, 0, 1, 1, 2, 2,
];

/// `Max_Tx_Size_Rect`[22].
pub const MAX_TX_SIZE_RECT: [u8; 22] = [
    0, 5, 6, 1, 7, 8, 2, 9, 10, 3, 11, 12, 4, 4, 4, 4, 13, 14, 15, 16, 17, 18,
];

/// `Max_Tx_Depth`[22].
pub const MAX_TX_DEPTH: [u8; 22] = [
    0, 1, 1, 1, 2, 2, 2, 3, 3, 3, 4, 4, 4, 4, 4, 4, 2, 2, 3, 3, 4, 4,
];

/// `Partition_Subsize`[10][22], its entries one after another.
pub const PARTITION_SUBSIZE: [u8; 220] = [
    0, 22, 22, 3, 22, 22, 6, 22, 22, 9, 22, 22, 12, 22, 22, 15, 22, 22, 22, 22, 22, 22, 22, 22, 22,
    2, 22, 22, 5, 22, 22, 8, 22, 22, 11, 22, 22, 14, 22, 22, 22, 22, 22, 22, 22, 22, 22, 1, 22, 22,
    4, 22, 22, 7, 22, 22, 10, 22, 22, 13, 22, 22, 22, 22, 22, 22, 22, 22, 22, 0, 22, 22, 3, 22, 22,
    6, 22, 22, 9, 22, 22, 12, 22, 22, 22, 22, 22, 22, 22, 22, 22, 2, 22, 22, 5, 22, 22, 8, 22, 22,
    11, 22, 22, 14, 22, 22, 22, 22, 22, 22, 22, 22, 22, 2, 22, 22, 5, 22, 22, 8, 22, 22, 11, 22,
    22, 14, 22, 22, 22, 22, 22, 22, 22, 22, 22, 1, 22, 22, 4, 22, 22, 7, 22, 22, 10, 22, 22, 13,
    22, 22, 22, 22, 22, 22, 22, 22, 22, 1, 22, 22, 4, 22, 22, 7, 22, 22, 10, 22, 22, 13, 22, 22,
    22, 22, 22, 22, 22, 22, 22, 22, 22, 22, 17, 22, 22, 19, 22, 22, 21, 22, 22, 22, 22, 22, 22, 22,
    22, 22, 22, 22, 22, 22, 22, 22, 16, 22, 22, 18, 22, 22, 20, 22, 22, 22, 22, 22, 22, 22, 22, 22,
];

/// `Subsampled_Size`[22][2][2], its entries one after another.
pub const SUBSAMPLED_SIZE: [u8; 88] = [
    0, 0, 0, 0, 1, 0, 22, 0, 2, 22, 0, 0, 3, 2, 1, 0, 4, 3, 22, 1, 5, 22, 3, 2, 6, 5, 4, 3, 7, 6,
    22, 4, 8, 22, 6, 5, 9, 8, 7, 6, 10, 9, 22, 7, 11, 22, 9, 8, 12, 11, 10, 9, 13, 12, 22, 10, 14,
    22, 12, 11, 15, 14, 13, 12, 16, 1, 22, 1, 17, 22, 2, 2, 18, 4, 22, 16, 19, 22, 5, 17, 20, 7,
    22, 18, 21, 22, 8, 19,
];

/// `Split_Tx_Size`[19].
pub const SPLIT_TX_SIZE: [u8; 19] = [0, 0, 1, 2, 3, 0, 0, 1, 1, 2, 2, 3, 3, 5, 6, 7, 8, 9, 10];

/// `Tx_Size_Sqr`[19].
pub const TX_SIZE_SQR: [u8; 19] = [0, 1, 2, 3, 4, 0, 0, 1, 1, 2, 2, 3, 3, 0, 0, 1, 1, 2, 2];

/// `Tx_Size_Sqr_Up`[19].
pub const TX_SIZE_SQR_UP: [u8; 19] = [0, 1, 2, 3, 4, 1, 1, 2, 2, 3, 3, 4, 4, 2, 2, 3, 3, 4, 4];

/// `Tx_Width`[19].
pub const TX_WIDTH: [u8; 19] = [
    4, 8, 16, 32, 64, 4, 8, 8, 16, 16, 32, 32, 64, 4, 16, 8, 32, 16, 64,
];

/// `Tx_Height`[19].
pub const TX_HEIGHT: [u8; 19] = [
    4, 8, 16, 32, 64, 8, 4, 16, 8, 32, 16, 64, 32, 16, 4, 32, 8, 64, 16,
];

/// `Tx_Width_Log2`[19].
pub const TX_WIDTH_LOG2: [u8; 19] = [2, 3, 4, 5, 6, 2, 3, 3, 4, 4, 5, 5, 6, 2, 4, 3, 5, 4, 6];

/// `Tx_Height_Log2`[19].
pub const TX_HEIGHT_LOG2: [u8; 19] = [2, 3, 4, 5, 6, 3, 2, 4, 3, 5, 4, 6, 5, 4, 2, 5, 3, 6, 4];

/// `Adjusted_Tx_Size`[19].
pub const ADJUSTED_TX_SIZE: [u8; 19] = [
    0, 1, 2, 3, 3, 5, 6, 7, 8, 9, 10, 3, 3, 13, 14, 15, 16, 9, 10,
];

/// `Wedge_Bits`[22].
pub const WEDGE_BITS: [u8; 22] = [
    0, 0, 0, 4, 4, 4, 4, 4, 4, 4, 0, 0, 0, 0, 0, 0, 0, 0, 4, 4, 0, 0,
];

/// `Mode_To_Txfm`[14].
pub const MODE_TO_TXFM: [u8; 14] = [0, 1, 2, 0, 3, 1, 2, 2, 1, 3, 1, 2, 3, 0];

/// `Tx_Type_In_Set_Intra`[3][16], its entries one after another.
pub const TX_TYPE_IN_SET_INTRA: [u8; 48] = [
    1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 0, 0, 0, 0, 0, 1, 1, 1, 0, 0, 0, 0,
    1, 1, 1, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0,
];

/// `Tx_Type_In_Set_Inter`[4][16], its entries one after another.
pub const TX_TYPE_IN_SET_INTER: [u8; 64] = [
    1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0,
];

/// `Tx_Type_Intra_Inv_Set1`[7].
pub const TX_TYPE_INTRA_INV_SET1: [u8; 7] = [9, 0, 10, 11, 3, 1, 2];

/// `Tx_Type_Intra_Inv_Set2`[5].
pub const TX_TYPE_INTRA_INV_SET2: [u8; 5] = [9, 0, 3, 1, 2];

/// `Tx_Type_Inter_Inv_Set1`[16].
pub const TX_TYPE_INTER_INV_SET1: [u8; 16] = [9, 10, 11, 12, 13, 14, 15, 0, 1, 2, 4, 5, 3, 6, 7, 8];

/// `Tx_Type_Inter_Inv_Set2`[12].
pub const TX_TYPE_INTER_INV_SET2: [u8; 12] = [9, 10, 11, 0, 1, 2, 4, 5, 3, 6, 7, 8];

/// `Tx_Type_Inter_Inv_Set3`[2].
pub const TX_TYPE_INTER_INV_SET3: [u8; 2] = [9, 0];

/// `Segmentation_Feature_Bits`[8].
pub const SEGMENTATION_FEATURE_BITS: [u8; 8] = [8, 6, 6, 6, 6, 3, 0, 0];

/// `Segmentation_Feature_Signed`[8].
pub const SEGMENTATION_FEATURE_SIGNED: [u8; 8] = [1, 1, 1, 1, 1, 0, 0, 0];

/// `Segmentation_Feature_Max`[8].
pub const SEGMENTATION_FEATURE_MAX: [u8; 8] = [255, 63, 63, 63, 63, 7, 0, 0];

/// `Remap_Lr_Type`[4].
pub const REMAP_LR_TYPE: [u8; 4] = [0, 3, 1, 2];

/// `Ref_Frame_List`[5].
pub const REF_FRAME_LIST: [u8; 5] = [2, 3, 5, 6, 7];

/// `Transform_Row_Shift`[19].
pub const TRANSFORM_ROW_SHIFT: [u8; 19] = [0, 1, 2, 2, 2, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2];
