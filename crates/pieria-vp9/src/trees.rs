//! The trees symbols are read with (9.3.1): each pair of entries is a node, an entry above 0
//! the place of another node and any other the value reached, negated.

/// `partition_tree`.
pub(crate) const PARTITION: [i8; 6] = [0, 2, -1, 4, -2, -3];
/// `intra_mode_tree`: DC, V, H, D45, D135, D117, D153, D207, D63 and TM are 0 to 9.
pub(crate) const INTRA_MODE: [i8; 18] = [
    0, 2, -9, 4, -1, 6, 8, 12, -2, 10, -4, -5, -3, 14, -8, 16, -6, -7,
];
/// `segment_tree`.
pub(crate) const SEGMENT: [i8; 14] = [2, 4, 6, 8, 10, 12, 0, -1, -2, -3, -4, -5, -6, -7];
/// `tx_size_32_tree`, `tx_size_16_tree` and `tx_size_8_tree`.
pub(crate) const TX_SIZE_32: [i8; 6] = [0, 2, -1, 4, -2, -3];
pub(crate) const TX_SIZE_16: [i8; 4] = [0, 2, -1, -2];
pub(crate) const TX_SIZE_8: [i8; 2] = [0, -1];
/// `inter_mode_tree`: the values are `inter_mode`, the mode less `NEARESTMV`.
pub(crate) const INTER_MODE: [i8; 6] = [-2, 2, 0, 4, -1, -3];
/// `interp_filter_tree`.
pub(crate) const INTERP_FILTER: [i8; 4] = [0, 2, -1, -2];
/// `mv_joint_tree`.
pub(crate) const MV_JOINT: [i8; 6] = [0, 2, -1, 4, -2, -3];
/// `mv_class_tree`.
pub(crate) const MV_CLASS: [i8; 20] = [
    0, 2, -1, 4, 6, 8, -2, -3, 10, 12, -4, -5, -6, 14, 16, 18, -7, -8, -9, -10,
];
/// `mv_fr_tree`.
pub(crate) const MV_FR: [i8; 6] = [0, 2, -1, 4, -2, -3];
/// `small_token_tree` (8.4.3), its two unused entries left out: the tokens the counts tell
/// apart.
pub(crate) const SMALL_TOKEN: [i8; 4] = [0, 2, -1, -2];
