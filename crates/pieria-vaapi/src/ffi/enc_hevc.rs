//! HEVC encoding structures, from `va/va_enc_hevc.h` and `va/va.h` of libva 2.24.1 (the
//! notice is in `ffi.rs`; `va_enc_hevc.h` carries the same, "Copyright (c) 2007-2014 Intel
//! Corporation"). C's bit fields are `u32` here, filled by the encoder's own code with the bits
//! in the order the headers declare them, from the least significant.

use std::mem::{offset_of, size_of};

use super::Id;

/// `VA_PICTURE_HEVC_INVALID`.
pub(crate) const PICTURE_INVALID: u32 = 0x1;
/// `VA_PICTURE_HEVC_RPS_ST_CURR_BEFORE`: a reference in `RefPicSetStCurrBefore`.
pub(crate) const RPS_ST_CURR_BEFORE: u32 = 0x10;

/// `VAConfigAttribType` values only HEVC encoders answer.
pub(crate) mod attrib {
    /// `VAConfigAttribEncHEVCFeatures`: two bits a tool, `VA_FEATURE_*`.
    pub(crate) const FEATURES: i32 = 50;
    /// `VAConfigAttribEncHEVCBlockSizes`: two bits a size limit.
    pub(crate) const BLOCK_SIZES: i32 = 51;
}

/// `VAPictureHEVC`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Picture {
    pub picture_id: Id,
    pub pic_order_cnt: i32,
    pub flags: u32,
    pub va_reserved: [u32; 4],
}

/// `VAEncSequenceParameterBufferHEVC`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct SequenceParameter {
    pub general_profile_idc: u8,
    pub general_level_idc: u8,
    pub general_tier_flag: u8,
    pub intra_period: u32,
    pub intra_idr_period: u32,
    pub ip_period: u32,
    pub bits_per_second: u32,
    pub pic_width_in_luma_samples: u16,
    pub pic_height_in_luma_samples: u16,
    /// `seq_fields`, from bit 0: `chroma_format_idc` (2), `separate_colour_plane_flag`,
    /// `bit_depth_luma_minus8` (3), `bit_depth_chroma_minus8` (3),
    /// `scaling_list_enabled_flag`, `strong_intra_smoothing_enabled_flag`, `amp_enabled_flag`,
    /// `sample_adaptive_offset_enabled_flag`, `pcm_enabled_flag`,
    /// `pcm_loop_filter_disabled_flag`, `sps_temporal_mvp_enabled_flag`, `low_delay_seq`,
    /// `hierachical_flag`.
    pub seq_fields: u32,
    pub log2_min_luma_coding_block_size_minus3: u8,
    pub log2_diff_max_min_luma_coding_block_size: u8,
    pub log2_min_transform_block_size_minus2: u8,
    pub log2_diff_max_min_transform_block_size: u8,
    pub max_transform_hierarchy_depth_inter: u8,
    pub max_transform_hierarchy_depth_intra: u8,
    pub pcm_sample_bit_depth_luma_minus1: u32,
    pub pcm_sample_bit_depth_chroma_minus1: u32,
    pub log2_min_pcm_luma_coding_block_size_minus3: u32,
    pub log2_max_pcm_luma_coding_block_size_minus3: u32,
    pub vui_parameters_present_flag: u8,
    /// `vui_fields`, from bit 0: `aspect_ratio_info_present_flag`,
    /// `neutral_chroma_indication_flag`, `field_seq_flag`, `vui_timing_info_present_flag`,
    /// `bitstream_restriction_flag`, `tiles_fixed_structure_flag`,
    /// `motion_vectors_over_pic_boundaries_flag`, `restricted_ref_pic_lists_flag`,
    /// `log2_max_mv_length_horizontal` (5), `log2_max_mv_length_vertical` (5).
    pub vui_fields: u32,
    pub aspect_ratio_idc: u8,
    pub sar_width: u32,
    pub sar_height: u32,
    pub vui_num_units_in_tick: u32,
    pub vui_time_scale: u32,
    pub min_spatial_segmentation_idc: u16,
    pub max_bytes_per_pic_denom: u8,
    pub max_bits_per_min_cu_denom: u8,
    pub scc_fields: u32,
    pub va_reserved: [u32; 7],
}

/// `VAEncPictureParameterBufferHEVC`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct PictureParameter {
    pub decoded_curr_pic: Picture,
    pub reference_frames: [Picture; 15],
    pub coded_buf: Id,
    pub collocated_ref_pic_index: u8,
    pub last_picture: u8,
    pub pic_init_qp: u8,
    pub diff_cu_qp_delta_depth: u8,
    pub pps_cb_qp_offset: i8,
    pub pps_cr_qp_offset: i8,
    pub num_tile_columns_minus1: u8,
    pub num_tile_rows_minus1: u8,
    pub column_width_minus1: [u8; 19],
    pub row_height_minus1: [u8; 21],
    pub log2_parallel_merge_level_minus2: u8,
    pub ctu_max_bitsize_allowed: u8,
    pub num_ref_idx_l0_default_active_minus1: u8,
    pub num_ref_idx_l1_default_active_minus1: u8,
    pub slice_pic_parameter_set_id: u8,
    pub nal_unit_type: u8,
    /// `pic_fields`, from bit 0: `idr_pic_flag`, `coding_type` (3: 1 I, 2 P, 3 B),
    /// `reference_pic_flag`, `dependent_slice_segments_enabled_flag`,
    /// `sign_data_hiding_enabled_flag`, `constrained_intra_pred_flag`,
    /// `transform_skip_enabled_flag`, `cu_qp_delta_enabled_flag`, `weighted_pred_flag`,
    /// `weighted_bipred_flag`, `transquant_bypass_enabled_flag`, `tiles_enabled_flag`,
    /// `entropy_coding_sync_enabled_flag`, `loop_filter_across_tiles_enabled_flag`,
    /// `pps_loop_filter_across_slices_enabled_flag`, `scaling_list_data_present_flag`,
    /// `screen_content_flag`, `enable_gpu_weighted_prediction`,
    /// `no_output_of_prior_pics_flag`.
    pub pic_fields: u32,
    pub hierarchical_level_plus1: u8,
    pub va_byte_reserved: u8,
    pub scc_fields: u16,
    pub va_reserved: [u32; 15],
}

/// `VAEncSliceParameterBufferHEVC`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct SliceParameter {
    pub slice_segment_address: u32,
    pub num_ctu_in_slice: u32,
    pub slice_type: u8,
    pub slice_pic_parameter_set_id: u8,
    pub num_ref_idx_l0_active_minus1: u8,
    pub num_ref_idx_l1_active_minus1: u8,
    pub ref_pic_list0: [Picture; 15],
    pub ref_pic_list1: [Picture; 15],
    pub luma_log2_weight_denom: u8,
    pub delta_chroma_log2_weight_denom: i8,
    pub delta_luma_weight_l0: [i8; 15],
    pub luma_offset_l0: [i8; 15],
    pub delta_chroma_weight_l0: [[i8; 2]; 15],
    pub chroma_offset_l0: [[i8; 2]; 15],
    pub delta_luma_weight_l1: [i8; 15],
    pub luma_offset_l1: [i8; 15],
    pub delta_chroma_weight_l1: [[i8; 2]; 15],
    pub chroma_offset_l1: [[i8; 2]; 15],
    pub max_num_merge_cand: u8,
    pub slice_qp_delta: i8,
    pub slice_cb_qp_offset: i8,
    pub slice_cr_qp_offset: i8,
    pub slice_beta_offset_div2: i8,
    pub slice_tc_offset_div2: i8,
    /// `slice_fields`, from bit 0: `last_slice_of_pic_flag`, `dependent_slice_segment_flag`,
    /// `colour_plane_id` (2), `slice_temporal_mvp_enabled_flag`, `slice_sao_luma_flag`,
    /// `slice_sao_chroma_flag`, `num_ref_idx_active_override_flag`, `mvd_l1_zero_flag`,
    /// `cabac_init_flag`, `slice_deblocking_filter_disabled_flag` (2),
    /// `slice_loop_filter_across_slices_enabled_flag`, `collocated_from_l0_flag`.
    pub slice_fields: u32,
    pub pred_weight_table_bit_offset: u32,
    pub pred_weight_table_bit_length: u32,
    pub va_reserved: [u32; 6],
}

const _: () = {
    assert!(size_of::<Picture>() == 28);
    assert!(size_of::<SequenceParameter>() == 116);
    assert!(size_of::<PictureParameter>() == 576);
    assert!(size_of::<SliceParameter>() == 1076);
    assert!(offset_of!(SequenceParameter, general_level_idc) == 1);
    assert!(offset_of!(SequenceParameter, general_tier_flag) == 2);
    assert!(offset_of!(SequenceParameter, intra_period) == 4);
    assert!(offset_of!(SequenceParameter, ip_period) == 12);
    assert!(offset_of!(SequenceParameter, bits_per_second) == 16);
    assert!(offset_of!(SequenceParameter, pic_width_in_luma_samples) == 20);
    assert!(offset_of!(SequenceParameter, seq_fields) == 24);
    assert!(offset_of!(SequenceParameter, log2_min_luma_coding_block_size_minus3) == 28);
    assert!(offset_of!(SequenceParameter, max_transform_hierarchy_depth_intra) == 33);
    assert!(offset_of!(SequenceParameter, pcm_sample_bit_depth_luma_minus1) == 36);
    assert!(
        offset_of!(
            SequenceParameter,
            log2_max_pcm_luma_coding_block_size_minus3
        ) == 48
    );
    assert!(offset_of!(SequenceParameter, vui_parameters_present_flag) == 52);
    assert!(offset_of!(SequenceParameter, vui_fields) == 56);
    assert!(offset_of!(SequenceParameter, aspect_ratio_idc) == 60);
    assert!(offset_of!(SequenceParameter, sar_width) == 64);
    assert!(offset_of!(SequenceParameter, vui_num_units_in_tick) == 72);
    assert!(offset_of!(SequenceParameter, vui_time_scale) == 76);
    assert!(offset_of!(SequenceParameter, min_spatial_segmentation_idc) == 80);
    assert!(offset_of!(SequenceParameter, max_bytes_per_pic_denom) == 82);
    assert!(offset_of!(SequenceParameter, max_bits_per_min_cu_denom) == 83);
    assert!(offset_of!(SequenceParameter, scc_fields) == 84);
    assert!(offset_of!(SequenceParameter, va_reserved) == 88);
    assert!(offset_of!(PictureParameter, reference_frames) == 28);
    assert!(offset_of!(PictureParameter, coded_buf) == 448);
    assert!(offset_of!(PictureParameter, collocated_ref_pic_index) == 452);
    assert!(offset_of!(PictureParameter, last_picture) == 453);
    assert!(offset_of!(PictureParameter, pic_init_qp) == 454);
    assert!(offset_of!(PictureParameter, diff_cu_qp_delta_depth) == 455);
    assert!(offset_of!(PictureParameter, pps_cb_qp_offset) == 456);
    assert!(offset_of!(PictureParameter, num_tile_columns_minus1) == 458);
    assert!(offset_of!(PictureParameter, column_width_minus1) == 460);
    assert!(offset_of!(PictureParameter, row_height_minus1) == 479);
    assert!(offset_of!(PictureParameter, log2_parallel_merge_level_minus2) == 500);
    assert!(offset_of!(PictureParameter, ctu_max_bitsize_allowed) == 501);
    assert!(offset_of!(PictureParameter, num_ref_idx_l0_default_active_minus1) == 502);
    assert!(offset_of!(PictureParameter, slice_pic_parameter_set_id) == 504);
    assert!(offset_of!(PictureParameter, nal_unit_type) == 505);
    assert!(offset_of!(PictureParameter, pic_fields) == 508);
    assert!(offset_of!(PictureParameter, hierarchical_level_plus1) == 512);
    assert!(offset_of!(PictureParameter, va_byte_reserved) == 513);
    assert!(offset_of!(PictureParameter, scc_fields) == 514);
    assert!(offset_of!(PictureParameter, va_reserved) == 516);
    assert!(offset_of!(SliceParameter, num_ctu_in_slice) == 4);
    assert!(offset_of!(SliceParameter, slice_type) == 8);
    assert!(offset_of!(SliceParameter, slice_pic_parameter_set_id) == 9);
    assert!(offset_of!(SliceParameter, num_ref_idx_l0_active_minus1) == 10);
    assert!(offset_of!(SliceParameter, num_ref_idx_l1_active_minus1) == 11);
    assert!(offset_of!(SliceParameter, ref_pic_list0) == 12);
    assert!(offset_of!(SliceParameter, ref_pic_list1) == 432);
    assert!(offset_of!(SliceParameter, luma_log2_weight_denom) == 852);
    assert!(offset_of!(SliceParameter, delta_chroma_log2_weight_denom) == 853);
    assert!(offset_of!(SliceParameter, delta_luma_weight_l0) == 854);
    assert!(offset_of!(SliceParameter, luma_offset_l0) == 869);
    assert!(offset_of!(SliceParameter, delta_chroma_weight_l0) == 884);
    assert!(offset_of!(SliceParameter, chroma_offset_l0) == 914);
    assert!(offset_of!(SliceParameter, delta_luma_weight_l1) == 944);
    assert!(offset_of!(SliceParameter, chroma_offset_l1) == 1004);
    assert!(offset_of!(SliceParameter, max_num_merge_cand) == 1034);
    assert!(offset_of!(SliceParameter, slice_qp_delta) == 1035);
    assert!(offset_of!(SliceParameter, slice_tc_offset_div2) == 1039);
    assert!(offset_of!(SliceParameter, slice_fields) == 1040);
    assert!(offset_of!(SliceParameter, pred_weight_table_bit_offset) == 1044);
    assert!(offset_of!(SliceParameter, pred_weight_table_bit_length) == 1048);
    assert!(offset_of!(SliceParameter, va_reserved) == 1052);
};
