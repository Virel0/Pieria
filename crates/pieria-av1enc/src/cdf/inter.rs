//! The default CDFs of the syntax elements inter frames add (10.3).
//!
//! Copied from the AV1 specification's text by `tables/extract.py`: run the script rather
//! than edit this file by hand.
//!
//! Source: AOMediaCodec/av1-spec, commit 5e04f3f, (c) 2018 The Alliance for Open Media.

/// `Default_Y_Mode_Cdf[4][14]`, flattened.
pub(crate) const Y_MODE: [u16; 56] = [
    22801, 23489, 24293, 24756, 25601, 26123, 26606, 27418, 27945, 29228, 29685, 30349, 32768, 0,
    18673, 19845, 22631, 23318, 23950, 24649, 25527, 27364, 28152, 29701, 29984, 30852, 32768, 0,
    19770, 20979, 23396, 23939, 24241, 24654, 25136, 27073, 27830, 29360, 29730, 30659, 32768, 0,
    20155, 21301, 22838, 23178, 23261, 23533, 23703, 24804, 25352, 26575, 27016, 28049, 32768, 0,
];

/// `Default_Is_Inter_Cdf[4][3]`, flattened.
pub(crate) const IS_INTER: [u16; 12] = [
    806, 32768, 0, 16662, 32768, 0, 20186, 32768, 0, 26538, 32768, 0,
];

/// `Default_Single_Ref_Cdf[3][6][3]`, flattened.
pub(crate) const SINGLE_REF: [u16; 54] = [
    4897, 32768, 0, 1555, 32768, 0, 4236, 32768, 0, 8650, 32768, 0, 904, 32768, 0, 1444, 32768, 0,
    16973, 32768, 0, 16751, 32768, 0, 19647, 32768, 0, 24773, 32768, 0, 11014, 32768, 0, 15087,
    32768, 0, 29744, 32768, 0, 30279, 32768, 0, 31194, 32768, 0, 31895, 32768, 0, 26875, 32768, 0,
    30304, 32768, 0,
];

/// `Default_New_Mv_Cdf[6][3]`, flattened.
pub(crate) const NEW_MV: [u16; 18] = [
    24035, 32768, 0, 16630, 32768, 0, 15339, 32768, 0, 8386, 32768, 0, 12222, 32768, 0, 4676,
    32768, 0,
];

/// `Default_Zero_Mv_Cdf[2][3]`, flattened.
pub(crate) const ZERO_MV: [u16; 6] = [2175, 32768, 0, 1054, 32768, 0];

/// `Default_Ref_Mv_Cdf[6][3]`, flattened.
pub(crate) const REF_MV: [u16; 18] = [
    23974, 32768, 0, 24188, 32768, 0, 17848, 32768, 0, 28622, 32768, 0, 24312, 32768, 0, 19923,
    32768, 0,
];

/// `Default_Drl_Mode_Cdf[3][3]`, flattened.
pub(crate) const DRL_MODE: [u16; 9] = [13104, 32768, 0, 24560, 32768, 0, 18945, 32768, 0];

/// `Default_Inter_Tx_Type_Set1_Cdf[2][17]`, flattened.
pub(crate) const INTER_TX_TYPE_SET1: [u16; 34] = [
    4458, 5560, 7695, 9709, 13330, 14789, 17537, 20266, 21504, 22848, 23934, 25474, 27727, 28915,
    30631, 32768, 0, 1645, 2573, 4778, 5711, 7807, 8622, 10522, 15357, 17674, 20408, 22517, 25010,
    27116, 28856, 30749, 32768, 0,
];

/// `Default_Inter_Tx_Type_Set2_Cdf[13]`.
pub(crate) const INTER_TX_TYPE_SET2: [u16; 13] = [
    770, 2421, 5225, 12907, 15819, 18927, 21561, 24089, 26595, 28526, 30529, 32768, 0,
];

/// `Default_Inter_Tx_Type_Set3_Cdf[4][3]`, flattened.
pub(crate) const INTER_TX_TYPE_SET3: [u16; 12] = [
    16384, 32768, 0, 4167, 32768, 0, 1998, 32768, 0, 748, 32768, 0,
];
