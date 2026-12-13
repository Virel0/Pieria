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

/// `Default_Mv_Joint_Cdf[5]`.
pub(crate) const MV_JOINT: [u16; 5] = [4096, 11264, 19328, 32768, 0];

/// `Default_Mv_Class_Cdf[2][12]`, flattened.
pub(crate) const MV_CLASS: [u16; 24] = [
    28672, 30976, 31858, 32320, 32551, 32656, 32740, 32757, 32762, 32767, 32768, 0, 28672, 30976,
    31858, 32320, 32551, 32656, 32740, 32757, 32762, 32767, 32768, 0,
];

/// `Default_Mv_Class0_Bit_Cdf[3]`.
pub(crate) const MV_CLASS0_BIT: [u16; 3] = [27648, 32768, 0];

/// `Default_Mv_Class0_Fr_Cdf[2][2][5]`, flattened.
pub(crate) const MV_CLASS0_FR: [u16; 20] = [
    16384, 24576, 26624, 32768, 0, 12288, 21248, 24128, 32768, 0, 16384, 24576, 26624, 32768, 0,
    12288, 21248, 24128, 32768, 0,
];

/// `Default_Mv_Class0_Hp_Cdf[3]`.
pub(crate) const MV_CLASS0_HP: [u16; 3] = [20480, 32768, 0];

/// `Default_Mv_Sign_Cdf[3]`.
pub(crate) const MV_SIGN: [u16; 3] = [16384, 32768, 0];

/// `Default_Mv_Bit_Cdf[10][3]`, flattened.
pub(crate) const MV_BIT: [u16; 30] = [
    17408, 32768, 0, 17920, 32768, 0, 18944, 32768, 0, 20480, 32768, 0, 22528, 32768, 0, 24576,
    32768, 0, 28672, 32768, 0, 29952, 32768, 0, 29952, 32768, 0, 30720, 32768, 0,
];

/// `Default_Mv_Fr_Cdf[2][5]`, flattened.
pub(crate) const MV_FR: [u16; 10] = [8192, 17408, 21248, 32768, 0, 8192, 17408, 21248, 32768, 0];

/// `Default_Mv_Hp_Cdf[3]`.
pub(crate) const MV_HP: [u16; 3] = [16384, 32768, 0];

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
