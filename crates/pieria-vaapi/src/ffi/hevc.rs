//! H.265's decode structures from `va/va.h` and `va/va_dec_hevc.h` (libva 2.24.1, under the
//! notice in `ffi.rs`; `va_dec_hevc.h` carries "Copyright (c) 2014 Intel Corporation"). The bit
//! fields C packs into a `uint32_t` are a `u32` here, built by `crate::hevc`, from the lowest bit
//! up in the order declared.

use std::mem::{offset_of, size_of};

use super::{INVALID_ID, Id};

/// `VA_PICTURE_HEVC_INVALID`.
pub(crate) const PICTURE_INVALID: u32 = 0x01;
/// `VA_PICTURE_HEVC_LONG_TERM_REFERENCE`.
pub(crate) const PICTURE_LONG_TERM: u32 = 0x08;
/// `VA_PICTURE_HEVC_RPS_ST_CURR_BEFORE`.
pub(crate) const RPS_ST_CURR_BEFORE: u32 = 0x10;
/// `VA_PICTURE_HEVC_RPS_ST_CURR_AFTER`.
pub(crate) const RPS_ST_CURR_AFTER: u32 = 0x20;
/// `VA_PICTURE_HEVC_RPS_LT_CURR`.
pub(crate) const RPS_LT_CURR: u32 = 0x40;
/// An entry of a slice's `RefPicList` that names no picture.
pub(crate) const NO_REFERENCE: u8 = 0xff;

/// `VAPictureHEVC`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Picture {
    pub picture_id: Id,
    pub pic_order_cnt: i32,
    pub flags: u32,
    pub va_reserved: [u32; 4],
}

impl Picture {
    /// An entry that names no picture.
    pub(crate) const INVALID: Self = Self {
        picture_id: INVALID_ID,
        pic_order_cnt: 0,
        flags: PICTURE_INVALID,
        va_reserved: [0; 4],
    };
}

/// `VAPictureParameterBufferHEVC`. `pic_fields` and `slice_parsing_fields` are the bit-field
/// unions' `value`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PictureParameterBuffer {
    pub curr_pic: Picture,
    pub reference_frames: [Picture; 15],
    pub pic_width_in_luma_samples: u16,
    pub pic_height_in_luma_samples: u16,
    pub pic_fields: u32,
    pub sps_max_dec_pic_buffering_minus1: u8,
    pub bit_depth_luma_minus8: u8,
    pub bit_depth_chroma_minus8: u8,
    pub pcm_sample_bit_depth_luma_minus1: u8,
    pub pcm_sample_bit_depth_chroma_minus1: u8,
    pub log2_min_luma_coding_block_size_minus3: u8,
    pub log2_diff_max_min_luma_coding_block_size: u8,
    pub log2_min_transform_block_size_minus2: u8,
    pub log2_diff_max_min_transform_block_size: u8,
    pub log2_min_pcm_luma_coding_block_size_minus3: u8,
    pub log2_diff_max_min_pcm_luma_coding_block_size: u8,
    pub max_transform_hierarchy_depth_intra: u8,
    pub max_transform_hierarchy_depth_inter: u8,
    pub init_qp_minus26: i8,
    pub diff_cu_qp_delta_depth: u8,
    pub pps_cb_qp_offset: i8,
    pub pps_cr_qp_offset: i8,
    pub log2_parallel_merge_level_minus2: u8,
    pub num_tile_columns_minus1: u8,
    pub num_tile_rows_minus1: u8,
    pub column_width_minus1: [u16; 19],
    pub row_height_minus1: [u16; 21],
    pub slice_parsing_fields: u32,
    pub log2_max_pic_order_cnt_lsb_minus4: u8,
    pub num_short_term_ref_pic_sets: u8,
    pub num_long_term_ref_pic_sps: u8,
    pub num_ref_idx_l0_default_active_minus1: u8,
    pub num_ref_idx_l1_default_active_minus1: u8,
    pub pps_beta_offset_div2: i8,
    pub pps_tc_offset_div2: i8,
    pub num_extra_slice_header_bits: u8,
    pub st_rps_bits: u32,
    pub va_reserved: [u32; 8],
}

/// `VASliceParameterBufferHEVC`. `long_slice_flags` is the bit-field union's `value`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SliceParameterBuffer {
    pub slice_data_size: u32,
    pub slice_data_offset: u32,
    pub slice_data_flag: u32,
    pub slice_data_byte_offset: u32,
    pub slice_segment_address: u32,
    pub ref_pic_list: [[u8; 15]; 2],
    pub long_slice_flags: u32,
    pub collocated_ref_idx: u8,
    pub num_ref_idx_l0_active_minus1: u8,
    pub num_ref_idx_l1_active_minus1: u8,
    pub slice_qp_delta: i8,
    pub slice_cb_qp_offset: i8,
    pub slice_cr_qp_offset: i8,
    pub slice_beta_offset_div2: i8,
    pub slice_tc_offset_div2: i8,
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
    pub five_minus_max_num_merge_cand: u8,
    pub num_entry_point_offsets: u16,
    pub entry_offset_to_subset_array: u16,
    pub slice_data_num_emu_prevn_bytes: u16,
    pub va_reserved: [u32; 2],
}

/// `VAIQMatrixBufferHEVC`: each list in the order H.265 codes it.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct IqMatrixBuffer {
    pub scaling_list_4x4: [[u8; 16]; 6],
    pub scaling_list_8x8: [[u8; 64]; 6],
    pub scaling_list_16x16: [[u8; 64]; 6],
    pub scaling_list_32x32: [[u8; 64]; 2],
    pub scaling_list_dc_16x16: [u8; 6],
    pub scaling_list_dc_32x32: [u8; 2],
    pub va_reserved: [u32; 4],
}

const _: () = {
    assert!(size_of::<Picture>() == 28);
    assert!(size_of::<PictureParameterBuffer>() == 604);
    assert!(offset_of!(PictureParameterBuffer, pic_width_in_luma_samples) == 448);
    assert!(offset_of!(PictureParameterBuffer, pic_fields) == 452);
    assert!(offset_of!(PictureParameterBuffer, sps_max_dec_pic_buffering_minus1) == 456);
    assert!(offset_of!(PictureParameterBuffer, column_width_minus1) == 476);
    assert!(offset_of!(PictureParameterBuffer, row_height_minus1) == 514);
    assert!(offset_of!(PictureParameterBuffer, slice_parsing_fields) == 556);
    assert!(offset_of!(PictureParameterBuffer, log2_max_pic_order_cnt_lsb_minus4) == 560);
    assert!(offset_of!(PictureParameterBuffer, st_rps_bits) == 568);
    assert!(offset_of!(PictureParameterBuffer, va_reserved) == 572);
    assert!(size_of::<SliceParameterBuffer>() == 264);
    assert!(offset_of!(SliceParameterBuffer, slice_data_byte_offset) == 12);
    assert!(offset_of!(SliceParameterBuffer, ref_pic_list) == 20);
    assert!(offset_of!(SliceParameterBuffer, long_slice_flags) == 52);
    assert!(offset_of!(SliceParameterBuffer, collocated_ref_idx) == 56);
    assert!(offset_of!(SliceParameterBuffer, delta_luma_weight_l0) == 66);
    assert!(offset_of!(SliceParameterBuffer, chroma_offset_l1) == 216);
    assert!(offset_of!(SliceParameterBuffer, five_minus_max_num_merge_cand) == 246);
    assert!(offset_of!(SliceParameterBuffer, num_entry_point_offsets) == 248);
    assert!(offset_of!(SliceParameterBuffer, slice_data_num_emu_prevn_bytes) == 252);
    assert!(offset_of!(SliceParameterBuffer, va_reserved) == 256);
    assert!(size_of::<IqMatrixBuffer>() == 1016);
    assert!(offset_of!(IqMatrixBuffer, scaling_list_dc_16x16) == 992);
    assert!(offset_of!(IqMatrixBuffer, va_reserved) == 1000);
};
