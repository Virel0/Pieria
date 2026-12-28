//! libva's HEVC parameter structures for a plan and a picture, holding the same values as the
//! headers `hevc.rs` writes.

use pieria_gpu::encode::Picture;

use super::{
    IDR_W_RADL, MERGE_CANDIDATES, MV_LENGTH, SLICE_B, TRAIL_R, bit_depth_minus8, init_qp, poc,
    pps_id, profile_idc, qp_delta, slice_type,
};
use crate::encode::h264::{EXTENDED_SAR, Targets};
use crate::encode::plan::Plan;
use crate::ffi::INVALID_ID;
use crate::ffi::enc_hevc::{
    PICTURE_INVALID, Picture as VaPicture, PictureParameter, RPS_ST_CURR_BEFORE, SequenceParameter,
    SliceParameter,
};

/// `VAEncSequenceParameterBufferHEVC` for the plan, matching the SPS.
pub(crate) fn sequence_parameter(plan: &Plan) -> SequenceParameter {
    let t = &plan.tools;
    let [width, height] = plan.coded_extent.map(|v| u16::try_from(v).unwrap_or(0));
    let [num, den] = plan.settings.frame_rate;
    let depth = bit_depth_minus8(plan.codec);
    let seq_fields = 1 // chroma_format_idc
        | depth << 3
        | depth << 6
        | u32::from(t.strong_intra_smoothing) << 10
        | u32::from(t.amp) << 11
        | u32::from(t.sao) << 12
        | u32::from(t.temporal_mvp) << 15
        | 1 << 16; // low_delay_seq: no picture refers to a later one
    let shape = plan.settings.sample_aspect_ratio;
    let [sar_width, sar_height] = shape.unwrap_or_default().map(u32::from);
    let vui_fields = u32::from(shape.is_some()) // aspect_ratio_info_present_flag
        | 1 << 3 // vui_timing_info_present_flag
        | 1 << 4 // bitstream_restriction_flag
        | 1 << 6 // motion_vectors_over_pic_boundaries_flag
        | 1 << 7 // restricted_ref_pic_lists_flag
        | MV_LENGTH << 8
        | MV_LENGTH << 13;
    SequenceParameter {
        general_profile_idc: profile_idc(plan.codec),
        general_level_idc: plan.level_idc,
        intra_period: plan.settings.gop,
        intra_idr_period: plan.settings.gop,
        ip_period: 1,
        // Pieria picks the QPs, so the driver has no rate to keep.
        bits_per_second: 0,
        pic_width_in_luma_samples: width,
        pic_height_in_luma_samples: height,
        seq_fields,
        log2_min_luma_coding_block_size_minus3: t.log2_min_cb - 3,
        log2_diff_max_min_luma_coding_block_size: t.log2_ctb - t.log2_min_cb,
        log2_min_transform_block_size_minus2: t.log2_min_tb - 2,
        log2_diff_max_min_transform_block_size: t.log2_max_tb - t.log2_min_tb,
        max_transform_hierarchy_depth_inter: t.depth_inter,
        max_transform_hierarchy_depth_intra: t.depth_intra,
        vui_parameters_present_flag: 1,
        vui_fields,
        aspect_ratio_idc: shape.map_or(0, |_| EXTENDED_SAR),
        sar_width,
        sar_height,
        vui_num_units_in_tick: den,
        vui_time_scale: num,
        max_bytes_per_pic_denom: 2,
        max_bits_per_min_cu_denom: 1,
        ..SequenceParameter::default()
    }
}

/// An unused entry of a picture list.
fn invalid() -> VaPicture {
    VaPicture {
        picture_id: INVALID_ID,
        flags: PICTURE_INVALID,
        ..VaPicture::default()
    }
}

/// The picture before `picture`, reconstructed in `surface`: in the picture's
/// `RefPicSetStCurrBefore`, through the SPS's reference picture set.
fn previous(picture: &Picture, surface: crate::ffi::Id) -> VaPicture {
    VaPicture {
        picture_id: surface,
        pic_order_cnt: poc(picture) - 1,
        flags: RPS_ST_CURR_BEFORE,
        ..VaPicture::default()
    }
}

/// `VAEncPictureParameterBufferHEVC` for `picture`, matching the PPS and slice header.
pub(crate) fn picture_parameter(
    plan: &Plan,
    picture: &Picture,
    targets: &Targets,
) -> PictureParameter {
    let t = &plan.tools;
    let mut reference_frames = [invalid(); 15];
    if let (Some(surface), Some(first)) = (targets.reference, reference_frames.first_mut()) {
        *first = previous(picture, surface);
    }
    // The collocated picture for temporal motion vector prediction: the reference, entry 0.
    let collocated = if t.temporal_mvp && targets.reference.is_some() {
        0
    } else {
        0xff
    };
    let coding_type: u32 = if picture.idr { 1 } else { 2 };
    let pic_fields = u32::from(picture.idr)
        | coding_type << 1
        | 1 << 4 // reference_pic_flag
        | u32::from(t.sign_data_hiding) << 6
        | u32::from(t.constrained_intra_pred) << 7
        | u32::from(t.transform_skip) << 8
        | u32::from(t.cu_qp_delta) << 9;
    PictureParameter {
        decoded_curr_pic: VaPicture {
            picture_id: targets.reconstructed,
            pic_order_cnt: poc(picture),
            ..VaPicture::default()
        },
        reference_frames,
        coded_buf: targets.coded,
        collocated_ref_pic_index: collocated,
        pic_init_qp: init_qp(plan),
        slice_pic_parameter_set_id: pps_id(plan),
        nal_unit_type: if picture.idr { IDR_W_RADL } else { TRAIL_R },
        pic_fields,
        ..PictureParameter::default()
    }
}

/// `VAEncSliceParameterBufferHEVC` for `picture`: one slice of every coding tree block. A
/// low-delay B slice's list 1 holds the same picture as its list 0.
pub(crate) fn slice_parameter(plan: &Plan, picture: &Picture, targets: &Targets) -> SliceParameter {
    let t = &plan.tools;
    let ctb = 1u32 << t.log2_ctb;
    let [width, height] = plan.coded_extent.map(|v| v.div_ceil(ctb));
    let mut list0 = [invalid(); 15];
    if let (Some(surface), Some(first)) = (targets.reference, list0.first_mut()) {
        *first = previous(picture, surface);
    }
    let slice_type = slice_type(plan, picture);
    let list1 = if slice_type == SLICE_B {
        list0
    } else {
        [invalid(); 15]
    };
    let temporal_mvp = t.temporal_mvp && !picture.idr;
    let slice_fields = 1 // last_slice_of_pic_flag
        | u32::from(temporal_mvp) << 4
        | u32::from(t.sao) << 5
        | u32::from(t.sao) << 6
        | 1 << 13; // collocated_from_l0_flag: sent as 1 in B slices, inferred 1 in P slices
    SliceParameter {
        num_ctu_in_slice: width * height,
        slice_type,
        slice_pic_parameter_set_id: pps_id(plan),
        ref_pic_list0: list0,
        ref_pic_list1: list1,
        max_num_merge_cand: MERGE_CANDIDATES,
        slice_qp_delta: qp_delta(plan),
        slice_fields,
        ..SliceParameter::default()
    }
}
