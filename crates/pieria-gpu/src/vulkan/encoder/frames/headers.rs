//! The Vulkan video headers' H.264 structures for one picture: its picture information with its
//! reference lists, its one slice's header, and what each DPB slot holds.

use std::ffi::c_void;
use std::ptr;

use ash::vk;
use ash::vk::native as std_video;

use super::super::params::clear;
use crate::encode::Picture;

/// `STD_VIDEO_H264_NO_REFERENCE_PICTURE`: an unused entry of a reference list.
const NO_REFERENCE: u8 = 0xFF;

/// The picture and slice types (`StdVideoH264PictureType`, `StdVideoH264SliceType`).
const PICTURE_P: u32 = std_video::StdVideoH264PictureType_STD_VIDEO_H264_PICTURE_TYPE_P;
const PICTURE_IDR: u32 = std_video::StdVideoH264PictureType_STD_VIDEO_H264_PICTURE_TYPE_IDR;
const SLICE_P: u32 = std_video::StdVideoH264SliceType_STD_VIDEO_H264_SLICE_TYPE_P;
const SLICE_I: u32 = std_video::StdVideoH264SliceType_STD_VIDEO_H264_SLICE_TYPE_I;

fn picture_type(p: &Picture) -> u32 {
    if p.idr { PICTURE_IDR } else { PICTURE_P }
}

/// What a DPB slot holds, as the encoder is told: the picture's type, `frame_num` and order.
pub(super) fn reference_info(p: &Picture) -> std_video::StdVideoEncodeH264ReferenceInfo {
    std_video::StdVideoEncodeH264ReferenceInfo {
        flags: std_video::StdVideoEncodeH264ReferenceInfoFlags {
            _bitfield_align_1: [],
            _bitfield_1: clear(),
        },
        primary_pic_type: picture_type(p),
        FrameNum: p.frame_num,
        PicOrderCnt: p.poc,
        long_term_pic_num: 0,
        long_term_frame_idx: 0,
        temporal_id: 0,
    }
}

/// One picture's H.264 structures. Pointers go between the members, so it's linked in place
/// by [`Headers::link`] and must not move after.
pub(super) struct Headers {
    lists: std_video::StdVideoEncodeH264ReferenceListsInfo,
    picture: std_video::StdVideoEncodeH264PictureInfo,
    slice_header: std_video::StdVideoEncodeH264SliceHeader,
    slice: vk::VideoEncodeH264NaluSliceInfoKHR<'static>,
    h264: vk::VideoEncodeH264PictureInfoKHR<'static>,
}

impl Headers {
    /// The structures for `p`, referring (for a P picture) to the DPB slot `reference`, with
    /// `constant_qp` for its slice (0 under rate control).
    pub(super) fn new(p: &Picture, reference: Option<u8>, constant_qp: i32) -> Self {
        let mut list0 = [NO_REFERENCE; 32];
        if let (Some(first), Some(slot)) = (list0.first_mut(), reference) {
            *first = slot;
        }
        let mut flags = std_video::StdVideoEncodeH264PictureInfoFlags {
            _bitfield_align_1: [],
            _bitfield_1: clear(),
        };
        flags.set_IdrPicFlag(u32::from(p.idr));
        flags.set_is_reference(1);
        Self {
            lists: std_video::StdVideoEncodeH264ReferenceListsInfo {
                flags: std_video::StdVideoEncodeH264ReferenceListsInfoFlags {
                    _bitfield_align_1: [],
                    _bitfield_1: clear(),
                },
                num_ref_idx_l0_active_minus1: 0,
                num_ref_idx_l1_active_minus1: 0,
                RefPicList0: list0,
                RefPicList1: [NO_REFERENCE; 32],
                refList0ModOpCount: 0,
                refList1ModOpCount: 0,
                refPicMarkingOpCount: 0,
                reserved1: [0; 7],
                pRefList0ModOperations: ptr::null(),
                pRefList1ModOperations: ptr::null(),
                pRefPicMarkingOperations: ptr::null(),
            },
            picture: std_video::StdVideoEncodeH264PictureInfo {
                flags,
                seq_parameter_set_id: 0,
                pic_parameter_set_id: 0,
                idr_pic_id: p.idr_pic_id,
                primary_pic_type: picture_type(p),
                frame_num: p.frame_num,
                PicOrderCnt: p.poc,
                temporal_id: 0,
                reserved1: [0; 3],
                pRefLists: ptr::null(),
            },
            slice_header: std_video::StdVideoEncodeH264SliceHeader {
                flags: std_video::StdVideoEncodeH264SliceHeaderFlags {
                    _bitfield_align_1: [],
                    _bitfield_1: clear(),
                },
                first_mb_in_slice: 0,
                slice_type: if p.idr { SLICE_I } else { SLICE_P },
                slice_alpha_c0_offset_div2: 0,
                slice_beta_offset_div2: 0,
                slice_qp_delta: 0,
                reserved1: 0,
                cabac_init_idc: std_video::StdVideoH264CabacInitIdc_STD_VIDEO_H264_CABAC_INIT_IDC_0,
                // 0: the deblocking filter on, as H.264's disable_deblocking_filter_idc has it.
                disable_deblocking_filter_idc: 0,
                pWeightTable: ptr::null(),
            },
            slice: vk::VideoEncodeH264NaluSliceInfoKHR {
                constant_qp,
                ..Default::default()
            },
            h264: vk::VideoEncodeH264PictureInfoKHR {
                nalu_slice_entry_count: 1,
                generate_prefix_nalu: vk::FALSE,
                ..Default::default()
            },
        }
    }

    /// Links the members and returns the H.264 picture information, to chain to the encode.
    pub(super) fn link(&mut self) -> *const c_void {
        self.picture.pRefLists = &self.lists;
        self.slice.p_std_slice_header = &self.slice_header;
        self.h264.p_nalu_slice_entries = &self.slice;
        self.h264.p_std_picture_info = &self.picture;
        ptr::from_ref(&self.h264).cast()
    }
}
