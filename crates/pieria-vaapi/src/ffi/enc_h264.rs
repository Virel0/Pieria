//! H.264 encoding structures, from `va/va_enc_h264.h` and `va/va.h` of libva 2.24.1 (the
//! notice is in `ffi.rs`; `va_enc_h264.h` carries the same, "Copyright (c) 2007-2011 Intel
//! Corporation"). C's bit fields are `u32` here, filled by the encoder's own code with the bits
//! in the order the headers declare them, from the least significant.

use std::mem::{offset_of, size_of};

use super::Id;

/// `VA_PICTURE_H264_INVALID`.
pub(crate) const PICTURE_INVALID: u32 = 0x1;
/// `VA_PICTURE_H264_SHORT_TERM_REFERENCE`.
pub(crate) const PICTURE_SHORT_TERM_REFERENCE: u32 = 0x8;

/// `VAPictureH264`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Picture {
    pub picture_id: Id,
    pub frame_idx: u32,
    pub flags: u32,
    pub top_field_order_cnt: i32,
    pub bottom_field_order_cnt: i32,
    pub va_reserved: [u32; 4],
}

/// `VAEncSequenceParameterBufferH264`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SequenceParameter {
    pub seq_parameter_set_id: u8,
    pub level_idc: u8,
    pub intra_period: u32,
    pub intra_idr_period: u32,
    pub ip_period: u32,
    pub bits_per_second: u32,
    pub max_num_ref_frames: u32,
    pub picture_width_in_mbs: u16,
    pub picture_height_in_mbs: u16,
    /// `seq_fields`, from bit 0: `chroma_format_idc` (2), `frame_mbs_only_flag`,
    /// `mb_adaptive_frame_field_flag`, `seq_scaling_matrix_present_flag`,
    /// `direct_8x8_inference_flag`, `log2_max_frame_num_minus4` (4), `pic_order_cnt_type` (2),
    /// `log2_max_pic_order_cnt_lsb_minus4` (4), `delta_pic_order_always_zero_flag`.
    pub seq_fields: u32,
    pub bit_depth_luma_minus8: u8,
    pub bit_depth_chroma_minus8: u8,
    pub num_ref_frames_in_pic_order_cnt_cycle: u8,
    pub offset_for_non_ref_pic: i32,
    pub offset_for_top_to_bottom_field: i32,
    pub offset_for_ref_frame: [i32; 256],
    pub frame_cropping_flag: u8,
    pub frame_crop_left_offset: u32,
    pub frame_crop_right_offset: u32,
    pub frame_crop_top_offset: u32,
    pub frame_crop_bottom_offset: u32,
    pub vui_parameters_present_flag: u8,
    /// `vui_fields`, from bit 0: `aspect_ratio_info_present_flag`,
    /// `timing_info_present_flag`, `bitstream_restriction_flag`,
    /// `log2_max_mv_length_horizontal` (5), `log2_max_mv_length_vertical` (5),
    /// `fixed_frame_rate_flag`, `low_delay_hrd_flag`,
    /// `motion_vectors_over_pic_boundaries_flag`.
    pub vui_fields: u32,
    pub aspect_ratio_idc: u8,
    pub sar_width: u32,
    pub sar_height: u32,
    pub num_units_in_tick: u32,
    pub time_scale: u32,
    pub va_reserved: [u32; 4],
}

impl Default for SequenceParameter {
    fn default() -> Self {
        Self {
            seq_parameter_set_id: 0,
            level_idc: 0,
            intra_period: 0,
            intra_idr_period: 0,
            ip_period: 0,
            bits_per_second: 0,
            max_num_ref_frames: 0,
            picture_width_in_mbs: 0,
            picture_height_in_mbs: 0,
            seq_fields: 0,
            bit_depth_luma_minus8: 0,
            bit_depth_chroma_minus8: 0,
            num_ref_frames_in_pic_order_cnt_cycle: 0,
            offset_for_non_ref_pic: 0,
            offset_for_top_to_bottom_field: 0,
            offset_for_ref_frame: [0; 256],
            frame_cropping_flag: 0,
            frame_crop_left_offset: 0,
            frame_crop_right_offset: 0,
            frame_crop_top_offset: 0,
            frame_crop_bottom_offset: 0,
            vui_parameters_present_flag: 0,
            vui_fields: 0,
            aspect_ratio_idc: 0,
            sar_width: 0,
            sar_height: 0,
            num_units_in_tick: 0,
            time_scale: 0,
            va_reserved: [0; 4],
        }
    }
}

/// `VAEncPictureParameterBufferH264`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct PictureParameter {
    pub curr_pic: Picture,
    pub reference_frames: [Picture; 16],
    pub coded_buf: Id,
    pub pic_parameter_set_id: u8,
    pub seq_parameter_set_id: u8,
    pub last_picture: u8,
    pub frame_num: u16,
    pub pic_init_qp: u8,
    pub num_ref_idx_l0_active_minus1: u8,
    pub num_ref_idx_l1_active_minus1: u8,
    pub chroma_qp_index_offset: i8,
    pub second_chroma_qp_index_offset: i8,
    /// `pic_fields`, from bit 0: `idr_pic_flag`, `reference_pic_flag` (2),
    /// `entropy_coding_mode_flag`, `weighted_pred_flag`, `weighted_bipred_idc` (2),
    /// `constrained_intra_pred_flag`, `transform_8x8_mode_flag`,
    /// `deblocking_filter_control_present_flag`, `redundant_pic_cnt_present_flag`,
    /// `pic_order_present_flag`, `pic_scaling_matrix_present_flag`.
    pub pic_fields: u32,
    pub va_reserved: [u32; 4],
}

/// `VAEncSliceParameterBufferH264`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct SliceParameter {
    pub macroblock_address: u32,
    pub num_macroblocks: u32,
    pub macroblock_info: Id,
    pub slice_type: u8,
    pub pic_parameter_set_id: u8,
    pub idr_pic_id: u16,
    pub pic_order_cnt_lsb: u16,
    pub delta_pic_order_cnt_bottom: i32,
    pub delta_pic_order_cnt: [i32; 2],
    pub direct_spatial_mv_pred_flag: u8,
    pub num_ref_idx_active_override_flag: u8,
    pub num_ref_idx_l0_active_minus1: u8,
    pub num_ref_idx_l1_active_minus1: u8,
    pub ref_pic_list0: [Picture; 32],
    pub ref_pic_list1: [Picture; 32],
    pub luma_log2_weight_denom: u8,
    pub chroma_log2_weight_denom: u8,
    pub luma_weight_l0_flag: u8,
    pub luma_weight_l0: [i16; 32],
    pub luma_offset_l0: [i16; 32],
    pub chroma_weight_l0_flag: u8,
    pub chroma_weight_l0: [[i16; 2]; 32],
    pub chroma_offset_l0: [[i16; 2]; 32],
    pub luma_weight_l1_flag: u8,
    pub luma_weight_l1: [i16; 32],
    pub luma_offset_l1: [i16; 32],
    pub chroma_weight_l1_flag: u8,
    pub chroma_weight_l1: [[i16; 2]; 32],
    pub chroma_offset_l1: [[i16; 2]; 32],
    pub cabac_init_idc: u8,
    pub slice_qp_delta: i8,
    pub disable_deblocking_filter_idc: u8,
    pub slice_alpha_c0_offset_div2: i8,
    pub slice_beta_offset_div2: i8,
    pub va_reserved: [u32; 4],
}

const _: () = {
    assert!(size_of::<Picture>() == 36);
    assert!(size_of::<SequenceParameter>() == 1132);
    assert!(offset_of!(SequenceParameter, intra_period) == 4);
    assert!(offset_of!(SequenceParameter, picture_width_in_mbs) == 24);
    assert!(offset_of!(SequenceParameter, seq_fields) == 28);
    assert!(offset_of!(SequenceParameter, bit_depth_luma_minus8) == 32);
    assert!(offset_of!(SequenceParameter, num_ref_frames_in_pic_order_cnt_cycle) == 34);
    assert!(offset_of!(SequenceParameter, offset_for_non_ref_pic) == 36);
    assert!(offset_of!(SequenceParameter, offset_for_ref_frame) == 44);
    assert!(offset_of!(SequenceParameter, frame_cropping_flag) == 1068);
    assert!(offset_of!(SequenceParameter, frame_crop_left_offset) == 1072);
    assert!(offset_of!(SequenceParameter, vui_parameters_present_flag) == 1088);
    assert!(offset_of!(SequenceParameter, vui_fields) == 1092);
    assert!(offset_of!(SequenceParameter, aspect_ratio_idc) == 1096);
    assert!(offset_of!(SequenceParameter, sar_width) == 1100);
    assert!(offset_of!(SequenceParameter, time_scale) == 1112);
    assert!(offset_of!(SequenceParameter, va_reserved) == 1116);
    assert!(size_of::<PictureParameter>() == 648);
    assert!(offset_of!(PictureParameter, reference_frames) == 36);
    assert!(offset_of!(PictureParameter, coded_buf) == 612);
    assert!(offset_of!(PictureParameter, pic_parameter_set_id) == 616);
    assert!(offset_of!(PictureParameter, last_picture) == 618);
    assert!(offset_of!(PictureParameter, frame_num) == 620);
    assert!(offset_of!(PictureParameter, pic_init_qp) == 622);
    assert!(offset_of!(PictureParameter, chroma_qp_index_offset) == 625);
    assert!(offset_of!(PictureParameter, pic_fields) == 628);
    assert!(offset_of!(PictureParameter, va_reserved) == 632);
    assert!(size_of::<SliceParameter>() == 3140);
    assert!(offset_of!(SliceParameter, macroblock_info) == 8);
    assert!(offset_of!(SliceParameter, slice_type) == 12);
    assert!(offset_of!(SliceParameter, idr_pic_id) == 14);
    assert!(offset_of!(SliceParameter, pic_order_cnt_lsb) == 16);
    assert!(offset_of!(SliceParameter, delta_pic_order_cnt_bottom) == 20);
    assert!(offset_of!(SliceParameter, delta_pic_order_cnt) == 24);
    assert!(offset_of!(SliceParameter, direct_spatial_mv_pred_flag) == 32);
    assert!(offset_of!(SliceParameter, num_ref_idx_l1_active_minus1) == 35);
    assert!(offset_of!(SliceParameter, ref_pic_list0) == 36);
    assert!(offset_of!(SliceParameter, ref_pic_list1) == 1188);
    assert!(offset_of!(SliceParameter, luma_log2_weight_denom) == 2340);
    assert!(offset_of!(SliceParameter, luma_weight_l0) == 2344);
    assert!(offset_of!(SliceParameter, chroma_weight_l0_flag) == 2472);
    assert!(offset_of!(SliceParameter, chroma_weight_l0) == 2474);
    assert!(offset_of!(SliceParameter, luma_weight_l1_flag) == 2730);
    assert!(offset_of!(SliceParameter, chroma_offset_l1) == 2990);
    assert!(offset_of!(SliceParameter, cabac_init_idc) == 3118);
    assert!(offset_of!(SliceParameter, slice_beta_offset_div2) == 3122);
    assert!(offset_of!(SliceParameter, va_reserved) == 3124);
};
