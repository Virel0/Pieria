// Translated by hand from the same `dynlink_cuviddec.h`, under the notice in `cuvid.rs`.

//! `CUVIDHEVCPICPARAMS`, its scaling lists in the order they're coded in.

use std::mem::{align_of, offset_of, size_of};

/// The most entries of `ref_pic_idx`, and of each of the current lists.
pub(crate) const HEVC_REFERENCES: usize = 16;
pub(crate) const HEVC_CURRENT: usize = 8;
/// The entries of `column_width_minus1` and `row_height_minus1`.
pub(crate) const HEVC_TILES: usize = 21;

/// `CUVIDHEVCPICPARAMS`, in the header's order. The range extension's fields, whose tools
/// Pieria's GPU path refuses, are the opaque `range_extension`, zero.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct HevcPicParams {
    pub pic_width_in_luma_samples: i32,
    pub pic_height_in_luma_samples: i32,
    pub log2_min_luma_coding_block_size_minus3: u8,
    pub log2_diff_max_min_luma_coding_block_size: u8,
    pub log2_min_transform_block_size_minus2: u8,
    pub log2_diff_max_min_transform_block_size: u8,
    pub pcm_enabled_flag: u8,
    pub log2_min_pcm_luma_coding_block_size_minus3: u8,
    pub log2_diff_max_min_pcm_luma_coding_block_size: u8,
    pub pcm_sample_bit_depth_luma_minus1: u8,
    pub pcm_sample_bit_depth_chroma_minus1: u8,
    pub pcm_loop_filter_disabled_flag: u8,
    pub strong_intra_smoothing_enabled_flag: u8,
    pub max_transform_hierarchy_depth_intra: u8,
    pub max_transform_hierarchy_depth_inter: u8,
    pub amp_enabled_flag: u8,
    pub separate_colour_plane_flag: u8,
    pub log2_max_pic_order_cnt_lsb_minus4: u8,
    pub num_short_term_ref_pic_sets: u8,
    pub long_term_ref_pics_present_flag: u8,
    pub num_long_term_ref_pics_sps: u8,
    pub sps_temporal_mvp_enabled_flag: u8,
    pub sample_adaptive_offset_enabled_flag: u8,
    pub scaling_list_enable_flag: u8,
    pub irap_pic_flag: u8,
    pub idr_pic_flag: u8,
    pub bit_depth_luma_minus8: u8,
    pub bit_depth_chroma_minus8: u8,
    /// `log2_max_transform_skip_block_size_minus2` to `high_precision_offsets_enabled_flag`,
    /// range extension fields, and the reserved bytes after them.
    pub extension: [u8; 14],
    pub dependent_slice_segments_enabled_flag: u8,
    pub slice_segment_header_extension_present_flag: u8,
    pub sign_data_hiding_enabled_flag: u8,
    pub cu_qp_delta_enabled_flag: u8,
    pub diff_cu_qp_delta_depth: u8,
    pub init_qp_minus26: i8,
    pub pps_cb_qp_offset: i8,
    pub pps_cr_qp_offset: i8,
    pub constrained_intra_pred_flag: u8,
    pub weighted_pred_flag: u8,
    pub weighted_bipred_flag: u8,
    pub transform_skip_enabled_flag: u8,
    pub transquant_bypass_enabled_flag: u8,
    pub entropy_coding_sync_enabled_flag: u8,
    pub log2_parallel_merge_level_minus2: u8,
    pub num_extra_slice_header_bits: u8,
    pub loop_filter_across_tiles_enabled_flag: u8,
    pub loop_filter_across_slices_enabled_flag: u8,
    pub output_flag_present_flag: u8,
    pub num_ref_idx_l0_default_active_minus1: u8,
    pub num_ref_idx_l1_default_active_minus1: u8,
    pub lists_modification_present_flag: u8,
    pub cabac_init_present_flag: u8,
    pub pps_slice_chroma_qp_offsets_present_flag: u8,
    pub deblocking_filter_override_enabled_flag: u8,
    pub pps_deblocking_filter_disabled_flag: u8,
    pub pps_beta_offset_div2: i8,
    pub pps_tc_offset_div2: i8,
    pub tiles_enabled_flag: u8,
    pub uniform_spacing_flag: u8,
    pub num_tile_columns_minus1: u8,
    pub num_tile_rows_minus1: u8,
    pub column_width_minus1: [u16; HEVC_TILES],
    pub row_height_minus1: [u16; HEVC_TILES],
    /// `sps_range_extension_flag` to `cr_qp_offset_list`, and the reserved bytes after them.
    pub range_extension: [u8; 28],
    pub reserved3: [u32; 8],
    pub num_bits_for_short_term_rps_in_slice: i32,
    pub num_delta_pocs_of_ref_rps_idx: i32,
    pub num_poc_total_curr: i32,
    pub num_poc_st_curr_before: i32,
    pub num_poc_st_curr_after: i32,
    pub num_poc_lt_curr: i32,
    pub curr_pic_order_cnt_val: i32,
    /// The stored references' surfaces, -1 for an entry not used.
    pub ref_pic_idx: [i32; HEVC_REFERENCES],
    pub pic_order_cnt_val: [i32; HEVC_REFERENCES],
    pub is_long_term: [u8; HEVC_REFERENCES],
    /// The current lists, as places in `ref_pic_idx`.
    pub ref_pic_set_st_curr_before: [u8; HEVC_CURRENT],
    pub ref_pic_set_st_curr_after: [u8; HEVC_CURRENT],
    pub ref_pic_set_lt_curr: [u8; HEVC_CURRENT],
    pub ref_pic_set_inter_layer: [[u8; HEVC_CURRENT]; 2],
    pub reserved4: [u32; 12],
    pub scaling_list_4x4: [[u8; 16]; 6],
    pub scaling_list_8x8: [[u8; 64]; 6],
    pub scaling_list_16x16: [[u8; 64]; 6],
    pub scaling_list_32x32: [[u8; 64]; 2],
    pub scaling_list_dc_16x16: [u8; 6],
    pub scaling_list_dc_32x32: [u8; 2],
}

// The size and offsets a C compiler gives the structure from the header.
const _: () = {
    assert!(size_of::<HevcPicParams>() == 1484 && align_of::<HevcPicParams>() == 4);
    assert!(offset_of!(HevcPicParams, pcm_sample_bit_depth_chroma_minus1) == 16);
    assert!(offset_of!(HevcPicParams, num_short_term_ref_pic_sets) == 24);
    assert!(offset_of!(HevcPicParams, bit_depth_luma_minus8) == 32);
    assert!(offset_of!(HevcPicParams, dependent_slice_segments_enabled_flag) == 48);
    assert!(offset_of!(HevcPicParams, tiles_enabled_flag) == 76);
    assert!(offset_of!(HevcPicParams, column_width_minus1) == 80);
    assert!(offset_of!(HevcPicParams, row_height_minus1) == 122);
    assert!(offset_of!(HevcPicParams, range_extension) == 164);
    assert!(offset_of!(HevcPicParams, reserved3) == 192);
    assert!(offset_of!(HevcPicParams, num_bits_for_short_term_rps_in_slice) == 224);
    assert!(offset_of!(HevcPicParams, curr_pic_order_cnt_val) == 248);
    assert!(offset_of!(HevcPicParams, ref_pic_idx) == 252);
    assert!(offset_of!(HevcPicParams, is_long_term) == 380);
    assert!(offset_of!(HevcPicParams, ref_pic_set_st_curr_before) == 396);
    assert!(offset_of!(HevcPicParams, reserved4) == 436);
    assert!(offset_of!(HevcPicParams, scaling_list_4x4) == 484);
    assert!(offset_of!(HevcPicParams, scaling_list_8x8) == 580);
    assert!(offset_of!(HevcPicParams, scaling_list_16x16) == 964);
    assert!(offset_of!(HevcPicParams, scaling_list_32x32) == 1348);
    assert!(offset_of!(HevcPicParams, scaling_list_dc_16x16) == 1476);
};
