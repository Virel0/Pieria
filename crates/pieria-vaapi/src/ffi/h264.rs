//! H.264's decode structures from `va/va.h` (libva 2.24.1, under the notice in `ffi.rs`). The
//! bit fields C packs into a `uint32_t` are a `u32` here, built by `crate::h264`: on the targets
//! Pieria builds for, C allocates them from the lowest bit up, in the order declared.

use std::mem::{offset_of, size_of};

use super::{INVALID_ID, Id};

/// `VA_PICTURE_H264_INVALID`.
pub(crate) const PICTURE_INVALID: u32 = 0x01;
/// `VA_PICTURE_H264_SHORT_TERM_REFERENCE`.
pub(crate) const PICTURE_SHORT_TERM: u32 = 0x08;
/// `VA_PICTURE_H264_LONG_TERM_REFERENCE`.
pub(crate) const PICTURE_LONG_TERM: u32 = 0x10;
/// `VA_PICTURE_H264_NON_EXISTING`.
pub(crate) const PICTURE_NON_EXISTING: u32 = 0x20;

/// `VAPictureH264`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Picture {
    pub picture_id: Id,
    pub frame_idx: u32,
    pub flags: u32,
    pub top_field_order_cnt: i32,
    pub bottom_field_order_cnt: i32,
    pub va_reserved: [u32; 4],
}

impl Picture {
    /// An entry that names no picture.
    pub(crate) const INVALID: Self = Self {
        picture_id: INVALID_ID,
        frame_idx: 0,
        flags: PICTURE_INVALID,
        top_field_order_cnt: 0,
        bottom_field_order_cnt: 0,
        va_reserved: [0; 4],
    };
}

/// `VAPictureParameterBufferH264`. `seq_fields` and `pic_fields` are the bit-field unions'
/// `value`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PictureParameterBuffer {
    pub curr_pic: Picture,
    pub reference_frames: [Picture; 16],
    pub picture_width_in_mbs_minus1: u16,
    pub picture_height_in_mbs_minus1: u16,
    pub bit_depth_luma_minus8: u8,
    pub bit_depth_chroma_minus8: u8,
    pub num_ref_frames: u8,
    pub seq_fields: u32,
    pub num_slice_groups_minus1: u8,
    pub slice_group_map_type: u8,
    pub slice_group_change_rate_minus1: u16,
    pub pic_init_qp_minus26: i8,
    pub pic_init_qs_minus26: i8,
    pub chroma_qp_index_offset: i8,
    pub second_chroma_qp_index_offset: i8,
    pub pic_fields: u32,
    pub frame_num: u16,
    pub va_reserved: [u32; 8],
}

/// `VAIQMatrixBufferH264`: the lists in raster order.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct IqMatrixBuffer {
    pub scaling_list_4x4: [[u8; 16]; 6],
    pub scaling_list_8x8: [[u8; 64]; 2],
    pub va_reserved: [u32; 4],
}

/// `VASliceParameterBufferH264`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SliceParameterBuffer {
    pub slice_data_size: u32,
    pub slice_data_offset: u32,
    pub slice_data_flag: u32,
    pub slice_data_bit_offset: u16,
    pub first_mb_in_slice: u16,
    pub slice_type: u8,
    pub direct_spatial_mv_pred_flag: u8,
    pub num_ref_idx_l0_active_minus1: u8,
    pub num_ref_idx_l1_active_minus1: u8,
    pub cabac_init_idc: u8,
    pub slice_qp_delta: i8,
    pub disable_deblocking_filter_idc: u8,
    pub slice_alpha_c0_offset_div2: i8,
    pub slice_beta_offset_div2: i8,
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
    pub va_reserved: [u32; 4],
}

impl SliceParameterBuffer {
    /// Every field zero and every list entry invalid.
    pub(crate) const EMPTY: Self = Self {
        slice_data_size: 0,
        slice_data_offset: 0,
        slice_data_flag: 0,
        slice_data_bit_offset: 0,
        first_mb_in_slice: 0,
        slice_type: 0,
        direct_spatial_mv_pred_flag: 0,
        num_ref_idx_l0_active_minus1: 0,
        num_ref_idx_l1_active_minus1: 0,
        cabac_init_idc: 0,
        slice_qp_delta: 0,
        disable_deblocking_filter_idc: 0,
        slice_alpha_c0_offset_div2: 0,
        slice_beta_offset_div2: 0,
        ref_pic_list0: [Picture::INVALID; 32],
        ref_pic_list1: [Picture::INVALID; 32],
        luma_log2_weight_denom: 0,
        chroma_log2_weight_denom: 0,
        luma_weight_l0_flag: 0,
        luma_weight_l0: [0; 32],
        luma_offset_l0: [0; 32],
        chroma_weight_l0_flag: 0,
        chroma_weight_l0: [[0; 2]; 32],
        chroma_offset_l0: [[0; 2]; 32],
        luma_weight_l1_flag: 0,
        luma_weight_l1: [0; 32],
        luma_offset_l1: [0; 32],
        chroma_weight_l1_flag: 0,
        chroma_weight_l1: [[0; 2]; 32],
        chroma_offset_l1: [[0; 2]; 32],
        va_reserved: [0; 4],
    };
}

const _: () = {
    assert!(size_of::<Picture>() == 36);
    assert!(size_of::<PictureParameterBuffer>() == 672);
    assert!(offset_of!(PictureParameterBuffer, seq_fields) == 620);
    assert!(offset_of!(PictureParameterBuffer, num_slice_groups_minus1) == 624);
    assert!(offset_of!(PictureParameterBuffer, pic_init_qp_minus26) == 628);
    assert!(offset_of!(PictureParameterBuffer, pic_fields) == 632);
    assert!(offset_of!(PictureParameterBuffer, frame_num) == 636);
    assert!(size_of::<IqMatrixBuffer>() == 240);
    assert!(size_of::<SliceParameterBuffer>() == 3128);
    assert!(offset_of!(SliceParameterBuffer, ref_pic_list0) == 28);
    assert!(offset_of!(SliceParameterBuffer, luma_log2_weight_denom) == 2332);
    assert!(offset_of!(SliceParameterBuffer, luma_weight_l0) == 2336);
    assert!(offset_of!(SliceParameterBuffer, chroma_weight_l0_flag) == 2464);
    assert!(offset_of!(SliceParameterBuffer, chroma_offset_l1) == 2982);
};
