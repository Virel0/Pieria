// Translated by hand from the same `dynlink_cuviddec.h`, under the notice in `cuvid.rs`.

//! `CUVIDH264PICPARAMS`, its scaling lists in raster order.

use std::mem::{align_of, offset_of, size_of};

/// The most entries of `dpb`.
pub(crate) const H264_DPB: usize = 16;

/// `CUVIDH264DPBENTRY`: a stored reference frame.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct H264DpbEntry {
    /// Its surface, -1 for a frame that doesn't exist.
    pub pic_idx: i32,
    /// `frame_num`, or `LongTermFrameIdx` for a long-term reference.
    pub frame_idx: i32,
    pub is_long_term: i32,
    pub not_existing: i32,
    /// 0 for an entry not used, 3 for both fields.
    pub used_for_reference: i32,
    pub field_order_cnt: [i32; 2],
}

impl H264DpbEntry {
    /// An entry not used.
    pub(crate) const UNUSED: Self = Self {
        pic_idx: -1,
        frame_idx: 0,
        is_long_term: 0,
        not_existing: 0,
        used_for_reference: 0,
        field_order_cnt: [0; 2],
    };
}

/// `CUVIDH264PICPARAMS`, in the header's order. The slice group map's address and the scalable
/// and multiview extensions, which Pieria never sets, are opaque and zero.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct H264PicParams {
    pub log2_max_frame_num_minus4: i32,
    pub pic_order_cnt_type: i32,
    pub log2_max_pic_order_cnt_lsb_minus4: i32,
    pub delta_pic_order_always_zero_flag: i32,
    pub frame_mbs_only_flag: i32,
    pub direct_8x8_inference_flag: i32,
    pub num_ref_frames: i32,
    pub residual_colour_transform_flag: u8,
    pub bit_depth_luma_minus8: u8,
    pub bit_depth_chroma_minus8: u8,
    pub qpprime_y_zero_transform_bypass_flag: u8,
    pub entropy_coding_mode_flag: i32,
    pub pic_order_present_flag: i32,
    pub num_ref_idx_l0_active_minus1: i32,
    pub num_ref_idx_l1_active_minus1: i32,
    pub weighted_pred_flag: i32,
    pub weighted_bipred_idc: i32,
    pub pic_init_qp_minus26: i32,
    pub deblocking_filter_control_present_flag: i32,
    pub redundant_pic_cnt_present_flag: i32,
    pub transform_8x8_mode_flag: i32,
    pub mbaff_frame_flag: i32,
    pub constrained_intra_pred_flag: i32,
    pub chroma_qp_index_offset: i32,
    pub second_chroma_qp_index_offset: i32,
    pub ref_pic_flag: i32,
    pub frame_num: i32,
    pub curr_field_order_cnt: [i32; 2],
    pub dpb: [H264DpbEntry; H264_DPB],
    pub weight_scale_4x4: [[u8; 16]; 6],
    pub weight_scale_8x8: [[u8; 64]; 2],
    pub fmo_aso_enable: u8,
    pub num_slice_groups_minus1: u8,
    pub slice_group_map_type: u8,
    pub pic_init_qs_minus26: i8,
    pub slice_group_change_rate_minus1: u32,
    pub fmo: u64,
    pub reserved: [u32; 12],
    pub extension: [u32; 36],
}

// The sizes and offsets a C compiler gives the structures from the header, where `long` is 64 bits.
const _: () = {
    assert!(size_of::<H264DpbEntry>() == 28);
    assert!(offset_of!(H264DpbEntry, used_for_reference) == 16);
    assert!(size_of::<H264PicParams>() == 984 && align_of::<H264PicParams>() == 8);
    assert!(offset_of!(H264PicParams, residual_colour_transform_flag) == 28);
    assert!(offset_of!(H264PicParams, entropy_coding_mode_flag) == 32);
    assert!(offset_of!(H264PicParams, ref_pic_flag) == 88);
    assert!(offset_of!(H264PicParams, curr_field_order_cnt) == 96);
    assert!(offset_of!(H264PicParams, dpb) == 104);
    assert!(offset_of!(H264PicParams, weight_scale_4x4) == 552);
    assert!(offset_of!(H264PicParams, weight_scale_8x8) == 648);
    assert!(offset_of!(H264PicParams, fmo_aso_enable) == 776);
    assert!(offset_of!(H264PicParams, pic_init_qs_minus26) == 779);
    assert!(offset_of!(H264PicParams, fmo) == 784);
    assert!(offset_of!(H264PicParams, reserved) == 792);
    assert!(offset_of!(H264PicParams, extension) == 840);
};
