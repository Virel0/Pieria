//! Where each CDF array lies in a [`Cdfs`](super::Cdfs) buffer, and the defaults of those that
//! don't depend on the quantizer. The arrays keep the shapes of the specification's default
//! tables (9.4); the motion vector ones are doubled for `MvCtx`.

use pieria_av1_tables::{cdf_inter as inter, cdf_intra as intra, cdf_palette as palette};

use super::Table;

/// `intra_frame_y_mode`: by the modes above and left, `[5][5]`.
pub(crate) const INTRA_FRAME_Y_MODE: Table = Table::first(14, 25);
/// `y_mode`: by the size group.
pub(crate) const Y_MODE: Table = INTRA_FRAME_Y_MODE.then(14, 4);
/// `uv_mode` without chroma from luma: by `YMode`.
pub(crate) const UV_MODE_CFL_NOT_ALLOWED: Table = Y_MODE.then(14, 13);
/// `uv_mode` with chroma from luma: by `YMode`.
pub(crate) const UV_MODE_CFL_ALLOWED: Table = UV_MODE_CFL_NOT_ALLOWED.then(15, 13);
/// `angle_delta_y` and `angle_delta_uv`: by the mode less `V_PRED`.
pub(crate) const ANGLE_DELTA: Table = UV_MODE_CFL_ALLOWED.then(8, 8);
/// `partition` of an 8x8 block: by the context.
pub(crate) const PARTITION_W8: Table = ANGLE_DELTA.then(5, 4);
/// `partition` of a 16x16 block.
pub(crate) const PARTITION_W16: Table = PARTITION_W8.then(11, 4);
/// `partition` of a 32x32 block.
pub(crate) const PARTITION_W32: Table = PARTITION_W16.then(11, 4);
/// `partition` of a 64x64 block.
pub(crate) const PARTITION_W64: Table = PARTITION_W32.then(11, 4);
/// `partition` of a 128x128 block.
pub(crate) const PARTITION_W128: Table = PARTITION_W64.then(9, 4);
/// `tx_depth` where the largest depth is 1: by the context.
pub(crate) const TX_8X8: Table = PARTITION_W128.then(3, 3);
/// `tx_depth` where the largest depth is 2.
pub(crate) const TX_16X16: Table = TX_8X8.then(4, 3);
/// `tx_depth` where the largest depth is 3.
pub(crate) const TX_32X32: Table = TX_16X16.then(4, 3);
/// `tx_depth` where the largest depth is 4.
pub(crate) const TX_64X64: Table = TX_32X32.then(4, 3);
/// `txfm_split`: by the context.
pub(crate) const TXFM_SPLIT: Table = TX_64X64.then(3, 21);
/// `use_filter_intra`: by the block size.
pub(crate) const FILTER_INTRA: Table = TXFM_SPLIT.then(3, 22);
/// `filter_intra_mode`.
pub(crate) const FILTER_INTRA_MODE: Table = FILTER_INTRA.then(6, 1);
/// `segment_id`: by the context.
pub(crate) const SEGMENT_ID: Table = FILTER_INTRA_MODE.then(9, 3);
/// `seg_id_predicted`: by the context.
pub(crate) const SEGMENT_ID_PREDICTED: Table = SEGMENT_ID.then(3, 3);
/// `skip`: by the context.
pub(crate) const SKIP: Table = SEGMENT_ID_PREDICTED.then(3, 3);
/// `use_intrabc`.
pub(crate) const INTRABC: Table = SKIP.then(3, 1);
/// `delta_q_abs`.
pub(crate) const DELTA_Q: Table = INTRABC.then(5, 1);
/// `delta_lf_abs` without `delta_lf_multi`.
pub(crate) const DELTA_LF: Table = DELTA_Q.then(5, 1);
/// `delta_lf_abs` with `delta_lf_multi`: by the filter level.
pub(crate) const DELTA_LF_MULTI: Table = DELTA_LF.then(5, 4);
/// `cfl_alpha_signs`.
pub(crate) const CFL_SIGN: Table = DELTA_LF_MULTI.then(9, 1);
/// `cfl_alpha_u` and `cfl_alpha_v`: by the context.
pub(crate) const CFL_ALPHA: Table = CFL_SIGN.then(17, 6);
/// `use_wiener`.
pub(crate) const USE_WIENER: Table = CFL_ALPHA.then(3, 1);
/// `use_sgrproj`.
pub(crate) const USE_SGRPROJ: Table = USE_WIENER.then(3, 1);
/// `restoration_type`.
pub(crate) const RESTORATION_TYPE: Table = USE_SGRPROJ.then(4, 1);
/// `intra_tx_type` in set 1: by the square transform size and the mode, `[2][13]`.
pub(crate) const INTRA_TX_TYPE_SET1: Table = RESTORATION_TYPE.then(8, 26);
/// `intra_tx_type` in set 2: by the square transform size and the mode, `[3][13]`.
pub(crate) const INTRA_TX_TYPE_SET2: Table = INTRA_TX_TYPE_SET1.then(6, 39);
/// `inter_tx_type` in set 1: by the square transform size.
pub(crate) const INTER_TX_TYPE_SET1: Table = INTRA_TX_TYPE_SET2.then(17, 2);
/// `inter_tx_type` in set 2.
pub(crate) const INTER_TX_TYPE_SET2: Table = INTER_TX_TYPE_SET1.then(13, 1);
/// `inter_tx_type` in set 3: by the square transform size.
pub(crate) const INTER_TX_TYPE_SET3: Table = INTER_TX_TYPE_SET2.then(3, 4);
/// `has_palette_y`: by the block size context and the context, `[7][3]`.
pub(crate) const PALETTE_Y_MODE: Table = INTER_TX_TYPE_SET3.then(3, 21);
/// `has_palette_uv`: by the context.
pub(crate) const PALETTE_UV_MODE: Table = PALETTE_Y_MODE.then(3, 2);
/// `palette_size_y_minus_2`: by the block size context.
pub(crate) const PALETTE_Y_SIZE: Table = PALETTE_UV_MODE.then(8, 7);
/// `palette_size_uv_minus_2`: by the block size context.
pub(crate) const PALETTE_UV_SIZE: Table = PALETTE_Y_SIZE.then(8, 7);
/// `palette_color_idx_y` of a palette of 2 colours: by the context.
pub(crate) const PALETTE_SIZE_2_Y_COLOR: Table = PALETTE_UV_SIZE.then(3, 5);
/// `palette_color_idx_y` of a palette of 3 colours: by the context.
pub(crate) const PALETTE_SIZE_3_Y_COLOR: Table = PALETTE_SIZE_2_Y_COLOR.then(4, 5);
/// `palette_color_idx_y` of a palette of 4 colours: by the context.
pub(crate) const PALETTE_SIZE_4_Y_COLOR: Table = PALETTE_SIZE_3_Y_COLOR.then(5, 5);
/// `palette_color_idx_y` of a palette of 5 colours: by the context.
pub(crate) const PALETTE_SIZE_5_Y_COLOR: Table = PALETTE_SIZE_4_Y_COLOR.then(6, 5);
/// `palette_color_idx_y` of a palette of 6 colours: by the context.
pub(crate) const PALETTE_SIZE_6_Y_COLOR: Table = PALETTE_SIZE_5_Y_COLOR.then(7, 5);
/// `palette_color_idx_y` of a palette of 7 colours: by the context.
pub(crate) const PALETTE_SIZE_7_Y_COLOR: Table = PALETTE_SIZE_6_Y_COLOR.then(8, 5);
/// `palette_color_idx_y` of a palette of 8 colours: by the context.
pub(crate) const PALETTE_SIZE_8_Y_COLOR: Table = PALETTE_SIZE_7_Y_COLOR.then(9, 5);
/// `palette_color_idx_uv` of a palette of 2 colours: by the context.
pub(crate) const PALETTE_SIZE_2_UV_COLOR: Table = PALETTE_SIZE_8_Y_COLOR.then(3, 5);
/// `palette_color_idx_uv` of a palette of 3 colours: by the context.
pub(crate) const PALETTE_SIZE_3_UV_COLOR: Table = PALETTE_SIZE_2_UV_COLOR.then(4, 5);
/// `palette_color_idx_uv` of a palette of 4 colours: by the context.
pub(crate) const PALETTE_SIZE_4_UV_COLOR: Table = PALETTE_SIZE_3_UV_COLOR.then(5, 5);
/// `palette_color_idx_uv` of a palette of 5 colours: by the context.
pub(crate) const PALETTE_SIZE_5_UV_COLOR: Table = PALETTE_SIZE_4_UV_COLOR.then(6, 5);
/// `palette_color_idx_uv` of a palette of 6 colours: by the context.
pub(crate) const PALETTE_SIZE_6_UV_COLOR: Table = PALETTE_SIZE_5_UV_COLOR.then(7, 5);
/// `palette_color_idx_uv` of a palette of 7 colours: by the context.
pub(crate) const PALETTE_SIZE_7_UV_COLOR: Table = PALETTE_SIZE_6_UV_COLOR.then(8, 5);
/// `palette_color_idx_uv` of a palette of 8 colours: by the context.
pub(crate) const PALETTE_SIZE_8_UV_COLOR: Table = PALETTE_SIZE_7_UV_COLOR.then(9, 5);
/// `is_inter`: by the context.
pub(crate) const IS_INTER: Table = PALETTE_SIZE_8_UV_COLOR.then(3, 4);
/// `comp_mode`: by the context.
pub(crate) const COMP_MODE: Table = IS_INTER.then(3, 5);
/// `skip_mode`: by the context.
pub(crate) const SKIP_MODE: Table = COMP_MODE.then(3, 3);
/// `comp_ref` and its `_p1`, `_p2`: by the context and which, `[3][3]`.
pub(crate) const COMP_REF: Table = SKIP_MODE.then(3, 9);
/// `comp_bwdref` and its `_p1`: by the context and which, `[3][2]`.
pub(crate) const COMP_BWD_REF: Table = COMP_REF.then(3, 6);
/// `single_ref_p1` to `_p6`: by the context and which, `[3][6]`.
pub(crate) const SINGLE_REF: Table = COMP_BWD_REF.then(3, 18);
/// `comp_ref_type`: by the context.
pub(crate) const COMP_REF_TYPE: Table = SINGLE_REF.then(3, 5);
/// `uni_comp_ref` and its `_p1`, `_p2`: by the context and which, `[3][3]`.
pub(crate) const UNI_COMP_REF: Table = COMP_REF_TYPE.then(3, 9);
/// `compound_mode`: by the context.
pub(crate) const COMPOUND_MODE: Table = UNI_COMP_REF.then(9, 8);
/// `new_mv`: by the context.
pub(crate) const NEW_MV: Table = COMPOUND_MODE.then(3, 6);
/// `zero_mv`: by the context.
pub(crate) const ZERO_MV: Table = NEW_MV.then(3, 2);
/// `ref_mv`: by the context.
pub(crate) const REF_MV: Table = ZERO_MV.then(3, 6);
/// `drl_mode`: by the context.
pub(crate) const DRL_MODE: Table = REF_MV.then(3, 3);
/// `interp_filter`: by the context.
pub(crate) const INTERP_FILTER: Table = DRL_MODE.then(4, 16);
/// `motion_mode`: by the block size.
pub(crate) const MOTION_MODE: Table = INTERP_FILTER.then(4, 22);
/// `use_obmc`: by the block size.
pub(crate) const USE_OBMC: Table = MOTION_MODE.then(3, 22);
/// `compound_idx`: by the context.
pub(crate) const COMPOUND_IDX: Table = USE_OBMC.then(3, 6);
/// `comp_group_idx`: by the context.
pub(crate) const COMP_GROUP_IDX: Table = COMPOUND_IDX.then(3, 6);
/// `compound_type`: by the block size.
pub(crate) const COMPOUND_TYPE: Table = COMP_GROUP_IDX.then(3, 22);
/// `interintra`: by the context.
pub(crate) const INTER_INTRA: Table = COMPOUND_TYPE.then(3, 3);
/// `interintra_mode`: by the context.
pub(crate) const INTER_INTRA_MODE: Table = INTER_INTRA.then(5, 3);
/// `wedge_index`: by the block size.
pub(crate) const WEDGE_INDEX: Table = INTER_INTRA_MODE.then(17, 22);
/// `wedge_interintra`: by the block size.
pub(crate) const WEDGE_INTER_INTRA: Table = WEDGE_INDEX.then(3, 22);
/// `mv_joint`: by `MvCtx`.
pub(crate) const MV_JOINT: Table = WEDGE_INTER_INTRA.then(5, 2);
/// `mv_class`: by `MvCtx` and the component, `[2][2]`.
pub(crate) const MV_CLASS: Table = MV_JOINT.then(12, 4);
/// `mv_class0_bit`: by `MvCtx` and the component.
pub(crate) const MV_CLASS0_BIT: Table = MV_CLASS.then(3, 4);
/// `mv_class0_fr`: by `MvCtx`, the component and `mv_class0_bit`, `[2][2][2]`.
pub(crate) const MV_CLASS0_FR: Table = MV_CLASS0_BIT.then(5, 8);
/// `mv_class0_hp`: by `MvCtx` and the component.
pub(crate) const MV_CLASS0_HP: Table = MV_CLASS0_FR.then(3, 4);
/// `mv_sign`: by `MvCtx` and the component.
pub(crate) const MV_SIGN: Table = MV_CLASS0_HP.then(3, 4);
/// `mv_bit`: by `MvCtx`, the component and the bit, `[2][2][10]`.
pub(crate) const MV_BIT: Table = MV_SIGN.then(3, 40);
/// `mv_fr`: by `MvCtx` and the component.
pub(crate) const MV_FR: Table = MV_BIT.then(5, 4);
/// `mv_hp`: by `MvCtx` and the component.
pub(crate) const MV_HP: Table = MV_FR.then(3, 4);
/// `all_zero`: by the transform size context and the context, `[5][13]`.
pub(crate) const TXB_SKIP: Table = MV_HP.then(3, 65);
/// `eob_pt_16`: by the plane type and the context, `[2][2]`.
pub(crate) const EOB_PT_16: Table = TXB_SKIP.then(6, 4);
/// `eob_pt_32`.
pub(crate) const EOB_PT_32: Table = EOB_PT_16.then(7, 4);
/// `eob_pt_64`.
pub(crate) const EOB_PT_64: Table = EOB_PT_32.then(8, 4);
/// `eob_pt_128`.
pub(crate) const EOB_PT_128: Table = EOB_PT_64.then(9, 4);
/// `eob_pt_256`.
pub(crate) const EOB_PT_256: Table = EOB_PT_128.then(10, 4);
/// `eob_pt_512`: by the plane type.
pub(crate) const EOB_PT_512: Table = EOB_PT_256.then(11, 2);
/// `eob_pt_1024`: by the plane type.
pub(crate) const EOB_PT_1024: Table = EOB_PT_512.then(12, 2);
/// `eob_extra`: by the transform size context, the plane type and the context, `[5][2][9]`.
pub(crate) const EOB_EXTRA: Table = EOB_PT_1024.then(3, 90);
/// `dc_sign`: by the plane type and the context, `[2][3]`.
pub(crate) const DC_SIGN: Table = EOB_EXTRA.then(3, 6);
/// `coeff_base_eob`: `[5][2][4]`.
pub(crate) const COEFF_BASE_EOB: Table = DC_SIGN.then(4, 40);
/// `coeff_base`: `[5][2][42]`.
pub(crate) const COEFF_BASE: Table = COEFF_BASE_EOB.then(5, 420);
/// `coeff_br`: `[5][2][21]`.
pub(crate) const COEFF_BR: Table = COEFF_BASE.then(5, 210);

/// The length of the buffer.
pub(crate) const TOTAL: usize = COEFF_BR.end();

/// Every array.
pub(crate) const ALL: [Table; 97] = [
    INTRA_FRAME_Y_MODE,
    Y_MODE,
    UV_MODE_CFL_NOT_ALLOWED,
    UV_MODE_CFL_ALLOWED,
    ANGLE_DELTA,
    PARTITION_W8,
    PARTITION_W16,
    PARTITION_W32,
    PARTITION_W64,
    PARTITION_W128,
    TX_8X8,
    TX_16X16,
    TX_32X32,
    TX_64X64,
    TXFM_SPLIT,
    FILTER_INTRA,
    FILTER_INTRA_MODE,
    SEGMENT_ID,
    SEGMENT_ID_PREDICTED,
    SKIP,
    INTRABC,
    DELTA_Q,
    DELTA_LF,
    DELTA_LF_MULTI,
    CFL_SIGN,
    CFL_ALPHA,
    USE_WIENER,
    USE_SGRPROJ,
    RESTORATION_TYPE,
    INTRA_TX_TYPE_SET1,
    INTRA_TX_TYPE_SET2,
    INTER_TX_TYPE_SET1,
    INTER_TX_TYPE_SET2,
    INTER_TX_TYPE_SET3,
    PALETTE_Y_MODE,
    PALETTE_UV_MODE,
    PALETTE_Y_SIZE,
    PALETTE_UV_SIZE,
    PALETTE_SIZE_2_Y_COLOR,
    PALETTE_SIZE_3_Y_COLOR,
    PALETTE_SIZE_4_Y_COLOR,
    PALETTE_SIZE_5_Y_COLOR,
    PALETTE_SIZE_6_Y_COLOR,
    PALETTE_SIZE_7_Y_COLOR,
    PALETTE_SIZE_8_Y_COLOR,
    PALETTE_SIZE_2_UV_COLOR,
    PALETTE_SIZE_3_UV_COLOR,
    PALETTE_SIZE_4_UV_COLOR,
    PALETTE_SIZE_5_UV_COLOR,
    PALETTE_SIZE_6_UV_COLOR,
    PALETTE_SIZE_7_UV_COLOR,
    PALETTE_SIZE_8_UV_COLOR,
    IS_INTER,
    COMP_MODE,
    SKIP_MODE,
    COMP_REF,
    COMP_BWD_REF,
    SINGLE_REF,
    COMP_REF_TYPE,
    UNI_COMP_REF,
    COMPOUND_MODE,
    NEW_MV,
    ZERO_MV,
    REF_MV,
    DRL_MODE,
    INTERP_FILTER,
    MOTION_MODE,
    USE_OBMC,
    COMPOUND_IDX,
    COMP_GROUP_IDX,
    COMPOUND_TYPE,
    INTER_INTRA,
    INTER_INTRA_MODE,
    WEDGE_INDEX,
    WEDGE_INTER_INTRA,
    MV_JOINT,
    MV_CLASS,
    MV_CLASS0_BIT,
    MV_CLASS0_FR,
    MV_CLASS0_HP,
    MV_SIGN,
    MV_BIT,
    MV_FR,
    MV_HP,
    TXB_SKIP,
    EOB_PT_16,
    EOB_PT_32,
    EOB_PT_64,
    EOB_PT_128,
    EOB_PT_256,
    EOB_PT_512,
    EOB_PT_1024,
    EOB_EXTRA,
    DC_SIGN,
    COEFF_BASE_EOB,
    COEFF_BASE,
    COEFF_BR,
];

/// The arrays that start from a default table as it stands.
pub(crate) const NON_COEFF: &[(Table, &[u16])] = &[
    (INTRA_FRAME_Y_MODE, &intra::INTRA_FRAME_Y_MODE),
    (Y_MODE, &intra::Y_MODE),
    (UV_MODE_CFL_NOT_ALLOWED, &intra::UV_MODE_CFL_NOT_ALLOWED),
    (UV_MODE_CFL_ALLOWED, &intra::UV_MODE_CFL_ALLOWED),
    (ANGLE_DELTA, &intra::ANGLE_DELTA),
    (PARTITION_W8, &intra::PARTITION_W8),
    (PARTITION_W16, &intra::PARTITION_W16),
    (PARTITION_W32, &intra::PARTITION_W32),
    (PARTITION_W64, &intra::PARTITION_W64),
    (PARTITION_W128, &intra::PARTITION_W128),
    (TX_8X8, &intra::TX_8X8),
    (TX_16X16, &intra::TX_16X16),
    (TX_32X32, &intra::TX_32X32),
    (TX_64X64, &intra::TX_64X64),
    (TXFM_SPLIT, &intra::TXFM_SPLIT),
    (FILTER_INTRA, &intra::FILTER_INTRA),
    (FILTER_INTRA_MODE, &intra::FILTER_INTRA_MODE),
    (SEGMENT_ID, &intra::SEGMENT_ID),
    (SEGMENT_ID_PREDICTED, &intra::SEGMENT_ID_PREDICTED),
    (SKIP, &intra::SKIP),
    (INTRABC, &intra::INTRABC),
    (DELTA_Q, &intra::DELTA_Q),
    (DELTA_LF, &intra::DELTA_LF),
    (CFL_SIGN, &intra::CFL_SIGN),
    (CFL_ALPHA, &intra::CFL_ALPHA),
    (USE_WIENER, &intra::USE_WIENER),
    (USE_SGRPROJ, &intra::USE_SGRPROJ),
    (RESTORATION_TYPE, &intra::RESTORATION_TYPE),
    (INTRA_TX_TYPE_SET1, &intra::INTRA_TX_TYPE_SET1),
    (INTRA_TX_TYPE_SET2, &intra::INTRA_TX_TYPE_SET2),
    (INTER_TX_TYPE_SET1, &intra::INTER_TX_TYPE_SET1),
    (INTER_TX_TYPE_SET2, &intra::INTER_TX_TYPE_SET2),
    (INTER_TX_TYPE_SET3, &intra::INTER_TX_TYPE_SET3),
    (PALETTE_Y_MODE, &palette::PALETTE_Y_MODE),
    (PALETTE_UV_MODE, &palette::PALETTE_UV_MODE),
    (PALETTE_Y_SIZE, &palette::PALETTE_Y_SIZE),
    (PALETTE_UV_SIZE, &palette::PALETTE_UV_SIZE),
    (PALETTE_SIZE_2_Y_COLOR, &palette::PALETTE_SIZE_2_Y_COLOR),
    (PALETTE_SIZE_3_Y_COLOR, &palette::PALETTE_SIZE_3_Y_COLOR),
    (PALETTE_SIZE_4_Y_COLOR, &palette::PALETTE_SIZE_4_Y_COLOR),
    (PALETTE_SIZE_5_Y_COLOR, &palette::PALETTE_SIZE_5_Y_COLOR),
    (PALETTE_SIZE_6_Y_COLOR, &palette::PALETTE_SIZE_6_Y_COLOR),
    (PALETTE_SIZE_7_Y_COLOR, &palette::PALETTE_SIZE_7_Y_COLOR),
    (PALETTE_SIZE_8_Y_COLOR, &palette::PALETTE_SIZE_8_Y_COLOR),
    (PALETTE_SIZE_2_UV_COLOR, &palette::PALETTE_SIZE_2_UV_COLOR),
    (PALETTE_SIZE_3_UV_COLOR, &palette::PALETTE_SIZE_3_UV_COLOR),
    (PALETTE_SIZE_4_UV_COLOR, &palette::PALETTE_SIZE_4_UV_COLOR),
    (PALETTE_SIZE_5_UV_COLOR, &palette::PALETTE_SIZE_5_UV_COLOR),
    (PALETTE_SIZE_6_UV_COLOR, &palette::PALETTE_SIZE_6_UV_COLOR),
    (PALETTE_SIZE_7_UV_COLOR, &palette::PALETTE_SIZE_7_UV_COLOR),
    (PALETTE_SIZE_8_UV_COLOR, &palette::PALETTE_SIZE_8_UV_COLOR),
    (IS_INTER, &inter::IS_INTER),
    (COMP_MODE, &inter::COMP_MODE),
    (SKIP_MODE, &inter::SKIP_MODE),
    (COMP_REF, &inter::COMP_REF),
    (COMP_BWD_REF, &inter::COMP_BWD_REF),
    (SINGLE_REF, &inter::SINGLE_REF),
    (COMP_REF_TYPE, &inter::COMP_REF_TYPE),
    (UNI_COMP_REF, &inter::UNI_COMP_REF),
    (COMPOUND_MODE, &inter::COMPOUND_MODE),
    (NEW_MV, &inter::NEW_MV),
    (ZERO_MV, &inter::ZERO_MV),
    (REF_MV, &inter::REF_MV),
    (DRL_MODE, &inter::DRL_MODE),
    (INTERP_FILTER, &inter::INTERP_FILTER),
    (MOTION_MODE, &inter::MOTION_MODE),
    (USE_OBMC, &inter::USE_OBMC),
    (COMPOUND_IDX, &inter::COMPOUND_IDX),
    (COMP_GROUP_IDX, &inter::COMP_GROUP_IDX),
    (COMPOUND_TYPE, &inter::COMPOUND_TYPE),
    (INTER_INTRA, &inter::INTER_INTRA),
    (INTER_INTRA_MODE, &inter::INTER_INTRA_MODE),
    (WEDGE_INDEX, &inter::WEDGE_INDEX),
    (WEDGE_INTER_INTRA, &inter::WEDGE_INTER_INTRA),
];

/// The motion vector arrays: each starts as two copies of its default table.
pub(crate) const MV: &[(Table, &[u16])] = &[
    (MV_JOINT, &inter::MV_JOINT),
    (MV_CLASS, &inter::MV_CLASS),
    (MV_CLASS0_BIT, &inter::MV_CLASS0_BIT),
    (MV_CLASS0_FR, &inter::MV_CLASS0_FR),
    (MV_CLASS0_HP, &inter::MV_CLASS0_HP),
    (MV_SIGN, &inter::MV_SIGN),
    (MV_BIT, &inter::MV_BIT),
    (MV_FR, &inter::MV_FR),
    (MV_HP, &inter::MV_HP),
];
