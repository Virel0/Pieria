//! The Vulkan video headers' H.265 structures for one picture: its picture information with
//! its reference lists, its one slice segment's header, and what each DPB slot holds. The
//! picture order count is the picture's place in its segment; a P picture refers to the
//! picture before through the SPS's one short-term set.

use std::ffi::c_void;
use std::ptr;

use ash::vk;
use ash::vk::native as std_video;

use super::super::h265::MERGE_CANDIDATES;
use super::super::params::clear;
use crate::encode::Picture;

/// `STD_VIDEO_H265_NO_REFERENCE_PICTURE`: an unused entry of a reference list.
const NO_REFERENCE: u8 = 0xFF;

const PICTURE_P: u32 = std_video::StdVideoH265PictureType_STD_VIDEO_H265_PICTURE_TYPE_P;
const PICTURE_IDR: u32 = std_video::StdVideoH265PictureType_STD_VIDEO_H265_PICTURE_TYPE_IDR;
const SLICE_P: u32 = std_video::StdVideoH265SliceType_STD_VIDEO_H265_SLICE_TYPE_P;
const SLICE_I: u32 = std_video::StdVideoH265SliceType_STD_VIDEO_H265_SLICE_TYPE_I;

/// What a DPB slot holds, as the encoder is told: an IDR or P picture at order count `poc`.
pub(super) fn reference_info(idr: bool, poc: i32) -> std_video::StdVideoEncodeH265ReferenceInfo {
    std_video::StdVideoEncodeH265ReferenceInfo {
        flags: std_video::StdVideoEncodeH265ReferenceInfoFlags {
            _bitfield_align_1: [],
            _bitfield_1: clear(),
        },
        pic_type: if idr { PICTURE_IDR } else { PICTURE_P },
        PicOrderCntVal: poc,
        TemporalId: 0,
    }
}

/// The tools a picture's slice uses, as the SPS turned them on.
#[derive(Clone, Copy)]
pub(super) struct SliceTools {
    pub(super) sao: bool,
    pub(super) temporal_mvp: bool,
}

/// One picture's H.265 structures. Pointers go between the members, so it's linked in place
/// by [`H265Headers::link`] and must not move after.
pub(super) struct H265Headers {
    lists: std_video::StdVideoEncodeH265ReferenceListsInfo,
    picture: std_video::StdVideoEncodeH265PictureInfo,
    slice_header: std_video::StdVideoEncodeH265SliceSegmentHeader,
    slice: vk::VideoEncodeH265NaluSliceSegmentInfoKHR<'static>,
    h265: vk::VideoEncodeH265PictureInfoKHR<'static>,
}

impl H265Headers {
    /// The structures for `p`, at order count `poc`, referring (for a P picture) to the DPB
    /// slot `p.reference_slot`, with `constant_qp` for its slice (0 under rate control).
    pub(super) fn new(p: &Picture, poc: i32, tools: SliceTools, constant_qp: i32) -> Self {
        let mut list0 = [NO_REFERENCE; 15];
        if let (Some(first), Some(slot)) = (list0.first_mut(), p.reference_slot) {
            *first = slot;
        }
        let mut flags = std_video::StdVideoEncodeH265PictureInfoFlags {
            _bitfield_align_1: [],
            _bitfield_1: clear(),
        };
        flags.set_is_reference(1);
        flags.set_IrapPicFlag(u32::from(p.idr));
        flags.set_pic_output_flag(1);
        flags.set_short_term_ref_pic_set_sps_flag(u32::from(!p.idr));
        flags.set_slice_temporal_mvp_enabled_flag(u32::from(tools.temporal_mvp && !p.idr));
        let mut slice_flags = std_video::StdVideoEncodeH265SliceSegmentHeaderFlags {
            _bitfield_align_1: [],
            _bitfield_1: clear(),
        };
        slice_flags.set_first_slice_segment_in_pic_flag(1);
        slice_flags.set_slice_sao_luma_flag(u32::from(tools.sao));
        slice_flags.set_slice_sao_chroma_flag(u32::from(tools.sao));
        slice_flags.set_collocated_from_l0_flag(1);
        slice_flags.set_slice_loop_filter_across_slices_enabled_flag(1);
        Self {
            lists: std_video::StdVideoEncodeH265ReferenceListsInfo {
                flags: std_video::StdVideoEncodeH265ReferenceListsInfoFlags {
                    _bitfield_align_1: [],
                    _bitfield_1: clear(),
                },
                num_ref_idx_l0_active_minus1: 0,
                num_ref_idx_l1_active_minus1: 0,
                RefPicList0: list0,
                RefPicList1: [NO_REFERENCE; 15],
                list_entry_l0: [0; 15],
                list_entry_l1: [0; 15],
            },
            picture: std_video::StdVideoEncodeH265PictureInfo {
                flags,
                pic_type: if p.idr { PICTURE_IDR } else { PICTURE_P },
                sps_video_parameter_set_id: 0,
                pps_seq_parameter_set_id: 0,
                pps_pic_parameter_set_id: 0,
                short_term_ref_pic_set_idx: 0,
                PicOrderCntVal: poc,
                TemporalId: 0,
                reserved1: [0; 7],
                pRefLists: ptr::null(),
                pShortTermRefPicSet: ptr::null(),
                pLongTermRefPics: ptr::null(),
            },
            slice_header: std_video::StdVideoEncodeH265SliceSegmentHeader {
                flags: slice_flags,
                slice_type: if p.idr { SLICE_I } else { SLICE_P },
                slice_segment_address: 0,
                collocated_ref_idx: 0,
                MaxNumMergeCand: MERGE_CANDIDATES,
                slice_cb_qp_offset: 0,
                slice_cr_qp_offset: 0,
                slice_beta_offset_div2: 0,
                slice_tc_offset_div2: 0,
                slice_act_y_qp_offset: 0,
                slice_act_cb_qp_offset: 0,
                slice_act_cr_qp_offset: 0,
                slice_qp_delta: 0,
                reserved1: 0,
                pWeightTable: ptr::null(),
            },
            slice: vk::VideoEncodeH265NaluSliceSegmentInfoKHR {
                constant_qp,
                ..Default::default()
            },
            h265: vk::VideoEncodeH265PictureInfoKHR {
                nalu_slice_segment_entry_count: 1,
                ..Default::default()
            },
        }
    }

    /// Links the members and returns the H.265 picture information, to chain to the encode.
    pub(super) fn link(&mut self) -> *const c_void {
        self.picture.pRefLists = &self.lists;
        self.slice.p_std_slice_segment_header = &self.slice_header;
        self.h265.p_nalu_slice_segment_entries = &self.slice;
        self.h265.p_std_picture_info = &self.picture;
        ptr::from_ref(&self.h265).cast()
    }
}
