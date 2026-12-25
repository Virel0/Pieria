//! H.264's headers for a closed segment (`docs/decisions/gpu-encode-segments.md`), written by
//! Pieria from ITU-T H.264 (clauses 7.3.2.1.1, 7.3.2.2, 7.3.3 and E.1.1) and given to the driver
//! twice: as packed headers, the bits the stream carries, and as libva's parameter structures,
//! the same values the driver encodes with. High profile, 4:2:0, 8-bit frames; CABAC with the
//! 8x8 transform; one slice per picture; an IDR picture then P pictures, each referring to the
//! one before.

use pieria_gpu::encode::{Picture, RateControl};

use super::bits::{Bits, nal_unit};
use super::plan::Plan;
use crate::ffi::INVALID_ID;
use crate::ffi::Id;
use crate::ffi::enc_h264::{
    PICTURE_INVALID, PICTURE_SHORT_TERM_REFERENCE, Picture as VaPicture, PictureParameter,
    SequenceParameter, SliceParameter,
};

/// `profile_idc` of High profile.
const HIGH: u8 = 100;
/// `slice_type` of P and I slices.
const SLICE_P: u8 = 0;
const SLICE_I: u8 = 2;
/// NAL unit headers (`forbidden_zero_bit`, `nal_ref_idc` 3, `nal_unit_type`).
const NAL_SPS: u8 = 0x67;
const NAL_PPS: u8 = 0x68;
const NAL_IDR: u8 = 0x65;
const NAL_NON_IDR: u8 = 0x61;

/// The QP every picture starts from: the constant QP asked for, else H.264's middle.
fn init_qp(plan: &Plan) -> u8 {
    match plan.settings.rate_control {
        RateControl::ConstantQp(qp) => qp,
        RateControl::Cbr(_) | RateControl::Vbr(_) => 26,
    }
}

/// The cropping the sequence parameter set gives, in its units of two samples: right and
/// bottom.
fn crop(plan: &Plan) -> [u32; 2] {
    let [coded_w, coded_h] = plan.coded_extent;
    [
        (coded_w - plan.settings.width) / 2,
        (coded_h - plan.settings.height) / 2,
    ]
}

/// The sequence parameter set as Annex B.
pub(crate) fn sps(plan: &Plan) -> Vec<u8> {
    let [width, height] = plan.coded_extent.map(|v| v / 16);
    let mut b = Bits::default();
    b.u(u32::from(HIGH), 8);
    b.u(0, 8); // constraint_set0..5_flag, reserved_zero_2bits
    b.u(u32::from(plan.level_idc), 8);
    b.ue(0); // seq_parameter_set_id
    b.ue(1); // chroma_format_idc: 4:2:0
    b.ue(0); // bit_depth_luma_minus8
    b.ue(0); // bit_depth_chroma_minus8
    b.flag(false); // qpprime_y_zero_transform_bypass_flag
    b.flag(false); // seq_scaling_matrix_present_flag
    b.ue(u32::from(plan.log2_max_frame_num) - 4);
    b.ue(0); // pic_order_cnt_type
    b.ue(u32::from(plan.log2_max_poc_lsb) - 4);
    b.ue(1); // max_num_ref_frames
    b.flag(false); // gaps_in_frame_num_value_allowed_flag
    b.ue(width - 1);
    b.ue(height - 1);
    b.flag(true); // frame_mbs_only_flag
    b.flag(true); // direct_8x8_inference_flag
    let [right, bottom] = crop(plan);
    let cropped = right != 0 || bottom != 0;
    b.flag(cropped);
    if cropped {
        b.ue(0);
        b.ue(right);
        b.ue(0);
        b.ue(bottom);
    }
    b.flag(true); // vui_parameters_present_flag
    vui(plan, &mut b);
    b.trailing();
    nal_unit(&[NAL_SPS], b.bytes())
}

/// The VUI: the frame rate as timing information (`time_scale` counts half frames, E.2.1) and a
/// bitstream restriction saying pictures come out in decoding order, as the Vulkan encoder's.
fn vui(plan: &Plan, b: &mut Bits) {
    let [num, den] = plan.settings.frame_rate;
    aspect(plan, b);
    b.flag(false); // overscan_info_present_flag
    b.flag(false); // video_signal_type_present_flag
    b.flag(false); // chroma_loc_info_present_flag
    b.flag(true); // timing_info_present_flag
    b.u(den, 32); // num_units_in_tick
    b.u(num.saturating_mul(2), 32); // time_scale
    b.flag(true); // fixed_frame_rate_flag
    b.flag(false); // nal_hrd_parameters_present_flag
    b.flag(false); // vcl_hrd_parameters_present_flag
    b.flag(false); // pic_struct_present_flag
    b.flag(true); // bitstream_restriction_flag
    b.flag(true); // motion_vectors_over_pic_boundaries_flag
    b.ue(2); // max_bytes_per_pic_denom
    b.ue(1); // max_bits_per_mb_denom
    b.ue(MV_LENGTH); // log2_max_mv_length_horizontal
    b.ue(MV_LENGTH); // log2_max_mv_length_vertical
    b.ue(0); // max_num_reorder_frames
    b.ue(1); // max_dec_frame_buffering
}

/// The pixels' shape: `aspect_ratio_info_present_flag` and, where there's one, `Extended_SAR` with
/// its two numbers (H.264 and H.265, E.2.1 and table E-1).
pub(super) fn aspect(plan: &Plan, b: &mut Bits) {
    b.flag(plan.settings.sample_aspect_ratio.is_some());
    if let Some([width, height]) = plan.settings.sample_aspect_ratio {
        b.u(u32::from(EXTENDED_SAR), 8); // aspect_ratio_idc
        b.u(u32::from(width), 16); // sar_width
        b.u(u32::from(height), 16); // sar_height
    }
}

/// `aspect_ratio_idc` where the two numbers follow.
pub(super) const EXTENDED_SAR: u8 = 255;

/// `log2_max_mv_length_*`: H.264's largest, its value when absent (E.2.1).
const MV_LENGTH: u32 = 15;

/// The picture parameter set as Annex B.
pub(crate) fn pps(plan: &Plan) -> Vec<u8> {
    let mut b = Bits::default();
    b.ue(0); // pic_parameter_set_id
    b.ue(0); // seq_parameter_set_id
    b.flag(true); // entropy_coding_mode_flag: CABAC
    b.flag(false); // bottom_field_pic_order_in_frame_present_flag
    b.ue(0); // num_slice_groups_minus1
    b.ue(0); // num_ref_idx_l0_default_active_minus1
    b.ue(0); // num_ref_idx_l1_default_active_minus1
    b.flag(false); // weighted_pred_flag
    b.u(0, 2); // weighted_bipred_idc
    b.se(i32::from(init_qp(plan)) - 26); // pic_init_qp_minus26
    b.se(0); // pic_init_qs_minus26
    b.se(0); // chroma_qp_index_offset
    b.flag(true); // deblocking_filter_control_present_flag
    b.flag(false); // constrained_intra_pred_flag
    b.flag(false); // redundant_pic_cnt_present_flag
    b.flag(true); // transform_8x8_mode_flag
    b.flag(false); // pic_scaling_matrix_present_flag
    b.se(0); // second_chroma_qp_index_offset
    b.trailing();
    nal_unit(&[NAL_PPS], b.bytes())
}

/// The slice header of `picture`, after its start code and NAL unit header, as the packed
/// slice header carries it: the bytes and the length in bits. No emulation prevention bytes:
/// the driver puts them in.
pub(crate) fn slice_header(plan: &Plan, picture: &Picture) -> (Vec<u8>, u32) {
    let mut b = Bits::default();
    b.u(1, 32); // start code
    b.u(
        u32::from(if picture.idr { NAL_IDR } else { NAL_NON_IDR }),
        8,
    );
    b.ue(0); // first_mb_in_slice
    b.ue(u32::from(slice_type(picture)));
    b.ue(0); // pic_parameter_set_id
    b.u(picture.frame_num, u32::from(plan.log2_max_frame_num));
    if picture.idr {
        b.ue(u32::from(picture.idr_pic_id));
    }
    b.u(poc_lsb(plan, picture), u32::from(plan.log2_max_poc_lsb));
    if !picture.idr {
        b.flag(false); // num_ref_idx_active_override_flag
        b.flag(false); // ref_pic_list_modification_flag_l0
    }
    if picture.idr {
        b.flag(false); // no_output_of_prior_pics_flag
        b.flag(false); // long_term_reference_flag
    } else {
        b.flag(false); // adaptive_ref_pic_marking_mode_flag
        b.ue(0); // cabac_init_idc, for slices other than I
    }
    b.se(0); // slice_qp_delta
    b.ue(0); // disable_deblocking_filter_idc
    b.se(0); // slice_alpha_c0_offset_div2
    b.se(0); // slice_beta_offset_div2
    let bits = u32::try_from(b.len()).unwrap_or(u32::MAX);
    (b.bytes().to_vec(), bits)
}

fn slice_type(picture: &Picture) -> u8 {
    if picture.idr { SLICE_I } else { SLICE_P }
}

fn poc_lsb(plan: &Plan, picture: &Picture) -> u32 {
    let modulus = 1u32 << plan.log2_max_poc_lsb.min(16);
    u32::try_from(picture.poc).unwrap_or(0) % modulus
}

/// `VAEncSequenceParameterBufferH264` for the plan, matching [`sps`].
pub(crate) fn sequence_parameter(plan: &Plan) -> SequenceParameter {
    let [width, height] = plan
        .coded_extent
        .map(|v| u16::try_from(v / 16).unwrap_or(0));
    let [num, den] = plan.settings.frame_rate;
    let [right, bottom] = crop(plan);
    let seq_fields = 1 // chroma_format_idc
        | 1 << 2 // frame_mbs_only_flag
        | 1 << 5 // direct_8x8_inference_flag
        | u32::from(plan.log2_max_frame_num - 4) << 6
        | u32::from(plan.log2_max_poc_lsb - 4) << 12;
    let shape = plan.settings.sample_aspect_ratio;
    let [sar_width, sar_height] = shape.unwrap_or_default().map(u32::from);
    let vui_fields = u32::from(shape.is_some()) // aspect_ratio_info_present_flag
        | 1 << 1 // timing_info_present_flag
        | 1 << 2 // bitstream_restriction_flag
        | MV_LENGTH << 3
        | MV_LENGTH << 8
        | 1 << 13 // fixed_frame_rate_flag
        | 1 << 15; // motion_vectors_over_pic_boundaries_flag
    SequenceParameter {
        level_idc: plan.level_idc,
        intra_period: plan.settings.gop,
        intra_idr_period: plan.settings.gop,
        ip_period: 1,
        bits_per_second: u32::try_from(plan.max_bitrate).unwrap_or(u32::MAX),
        max_num_ref_frames: 1,
        picture_width_in_mbs: width,
        picture_height_in_mbs: height,
        seq_fields,
        frame_cropping_flag: u8::from(right != 0 || bottom != 0),
        frame_crop_right_offset: right,
        frame_crop_bottom_offset: bottom,
        vui_parameters_present_flag: 1,
        vui_fields,
        aspect_ratio_idc: shape.map_or(0, |_| EXTENDED_SAR),
        sar_width,
        sar_height,
        num_units_in_tick: den,
        time_scale: num.saturating_mul(2),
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

/// The reconstructed picture in `surface`, as a short-term reference.
fn reference(surface: Id, frame_num: u32, poc: i32) -> VaPicture {
    VaPicture {
        picture_id: surface,
        frame_idx: frame_num,
        flags: PICTURE_SHORT_TERM_REFERENCE,
        top_field_order_cnt: poc,
        bottom_field_order_cnt: poc,
        ..VaPicture::default()
    }
}

/// The surfaces a picture is encoded with: where its reconstruction goes, the reconstruction
/// it refers to (for a P picture) and the coded buffer its bitstream goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Targets {
    pub(crate) reconstructed: Id,
    pub(crate) reference: Option<Id>,
    pub(crate) coded: Id,
}

/// `VAEncPictureParameterBufferH264` for `picture`, matching [`pps`] and [`slice_header`].
pub(crate) fn picture_parameter(
    plan: &Plan,
    picture: &Picture,
    targets: &Targets,
) -> PictureParameter {
    let mut reference_frames = [invalid(); 16];
    if let (Some(surface), Some(first)) = (targets.reference, reference_frames.first_mut()) {
        *first = previous(plan, picture, surface);
    }
    let pic_fields = u32::from(picture.idr) // idr_pic_flag
        | 1 << 1 // reference_pic_flag
        | 1 << 3 // entropy_coding_mode_flag
        | 1 << 8 // transform_8x8_mode_flag
        | 1 << 9; // deblocking_filter_control_present_flag
    PictureParameter {
        curr_pic: reference(targets.reconstructed, picture.frame_num, picture.poc),
        reference_frames,
        coded_buf: targets.coded,
        frame_num: u16::try_from(picture.frame_num).unwrap_or(0),
        pic_init_qp: init_qp(plan),
        pic_fields,
        ..PictureParameter::default()
    }
}

/// The picture before `picture` in its segment, in `surface`.
fn previous(plan: &Plan, picture: &Picture, surface: Id) -> VaPicture {
    let modulus = 1u32 << plan.log2_max_frame_num.min(16);
    let frame_num = (picture.frame_num + modulus - 1) % modulus;
    reference(surface, frame_num, picture.poc - 2)
}

/// `VAEncSliceParameterBufferH264` for `picture`: one slice of every macroblock.
pub(crate) fn slice_parameter(plan: &Plan, picture: &Picture, targets: &Targets) -> SliceParameter {
    let [width, height] = plan.coded_extent.map(|v| v / 16);
    let mut list0 = [invalid(); 32];
    if let (Some(surface), Some(first)) = (targets.reference, list0.first_mut()) {
        *first = previous(plan, picture, surface);
    }
    SliceParameter {
        num_macroblocks: width * height,
        macroblock_info: INVALID_ID,
        slice_type: slice_type(picture),
        idr_pic_id: picture.idr_pic_id,
        pic_order_cnt_lsb: u16::try_from(poc_lsb(plan, picture)).unwrap_or(0),
        ref_pic_list0: list0,
        ref_pic_list1: [invalid(); 32],
        ..SliceParameter::default()
    }
}

#[cfg(test)]
mod tests;
