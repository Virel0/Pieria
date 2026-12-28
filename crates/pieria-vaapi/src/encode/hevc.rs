//! H.265's headers for a closed segment, written by Pieria from ITU-T H.265 (clauses 7.3.2.1 to
//! 7.3.2.3, 7.3.3, 7.3.6.1, 7.3.7 and E.2.1) and given to the driver as packed headers beside
//! libva's parameter structures (`hevc/params.rs`). Main or Main 10, 4:2:0, one slice per
//! picture, the block sizes and tools of `tools::Tools`; an IDR picture (`IDR_W_RADL`), then
//! inter pictures (`TRAIL_R`) each referring to the one before through the SPS's one short-term
//! reference picture set; the picture order count counts pictures from the segment's start.
//! Inter pictures are P slices, or low-delay B slices where the driver wants both lists filled:
//! list 1 is then built from the same set (8.3.4), so it holds the same picture as list 0.

pub(crate) mod params;
pub(crate) mod tools;

use pieria_gpu::encode::{Picture, RateControl};

use super::bits::{Bits, nal_unit};
use super::h264::aspect;
use super::plan::{Codec, Plan};

/// NAL unit types (table 7-1).
pub(crate) const TRAIL_R: u8 = 1;
pub(crate) const IDR_W_RADL: u8 = 19;
pub(crate) const VPS: u8 = 32;
pub(crate) const SPS: u8 = 33;
pub(crate) const PPS: u8 = 34;
/// `slice_type` of B, P and I slices.
pub(crate) const SLICE_B: u8 = 0;
pub(crate) const SLICE_P: u8 = 1;
pub(crate) const SLICE_I: u8 = 2;
/// `five_minus_max_num_merge_cand`: five merge candidates.
pub(crate) const MERGE_CANDIDATES: u8 = 5;
/// `log2_max_mv_length_*`: H.265's largest (E.3.1).
pub(crate) const MV_LENGTH: u32 = 15;

/// A NAL unit header: `nal_unit_type`, layer 0, `nuh_temporal_id_plus1` 1.
fn header(nal_unit_type: u8) -> [u8; 2] {
    [nal_unit_type << 1, 1]
}

/// `general_profile_idc`: 1 for Main, 2 for Main 10.
pub(crate) fn profile_idc(codec: Codec) -> u8 {
    if codec == Codec::Hevc10 { 2 } else { 1 }
}

/// `bit_depth_luma_minus8` and `_chroma_`.
pub(crate) fn bit_depth_minus8(codec: Codec) -> u32 {
    if codec == Codec::Hevc10 { 2 } else { 0 }
}

/// The picture parameter sets of a stream whose QP changes, and the first one's QP: each is for the
/// QP it names and the ones beside it. Hardware codes a picture far from the QP of its PPS as if it
/// were nearer (`docs/decisions/gpu-vaapi-encode.md`).
const PPS_COUNT: u8 = 14;
const FIRST_QP: u8 = 11;
const QPS_EACH: u8 = 3;

/// `pps_pic_parameter_set_id` of the one the picture being sent refers to.
pub(crate) fn pps_id(plan: &Plan) -> u8 {
    match plan.settings.rate_control {
        RateControl::ConstantQp(_) => 0,
        RateControl::Cbr(_) | RateControl::Vbr(_) => {
            (plan.slice_qp.saturating_sub(FIRST_QP - 1) / QPS_EACH).min(PPS_COUNT - 1)
        }
    }
}

/// The QP that picture parameter set `id` names: the constant QP asked for, or its own.
fn pps_qp(plan: &Plan, id: u8) -> u8 {
    match plan.settings.rate_control {
        RateControl::ConstantQp(qp) => qp,
        RateControl::Cbr(_) | RateControl::Vbr(_) => FIRST_QP + QPS_EACH * id,
    }
}

/// The QP the picture being sent tells its own from: its PPS's.
pub(crate) fn init_qp(plan: &Plan) -> u8 {
    pps_qp(plan, pps_id(plan))
}

/// `slice_qp_delta` of the picture being sent.
pub(crate) fn qp_delta(plan: &Plan) -> i8 {
    let delta = i16::from(plan.slice_qp) - i16::from(init_qp(plan));
    i8::try_from(delta).unwrap_or(0)
}

/// The conformance window's right and bottom offsets, in units of two samples (4:2:0).
pub(crate) fn crop(plan: &Plan) -> [u32; 2] {
    let [coded_w, coded_h] = plan.coded_extent;
    [
        (coded_w - plan.settings.width) / 2,
        (coded_h - plan.settings.height) / 2,
    ]
}

/// `profile_tier_level( 1, 0 )`: Main tier, progressive frames.
fn profile_tier_level(plan: &Plan, b: &mut Bits) {
    let idc = profile_idc(plan.codec);
    b.u(0, 2); // general_profile_space
    b.flag(false); // general_tier_flag
    b.u(u32::from(idc), 5);
    // general_profile_compatibility_flag[ j ]: Main streams are Main 10 streams too.
    // Flag j is bit 31 - j of the 32.
    let compatible = if idc == 1 { 0b011 } else { 0b001 };
    b.u(compatible << 29, 32);
    b.flag(true); // general_progressive_source_flag
    b.flag(false); // general_interlaced_source_flag
    b.flag(false); // general_non_packed_constraint_flag
    b.flag(true); // general_frame_only_constraint_flag
    b.u(0, 32); // general_reserved_zero_43bits, then general_inbld_flag
    b.u(0, 12);
    b.u(u32::from(plan.level_idc), 8);
}

/// The video parameter set as Annex B.
pub(crate) fn vps(plan: &Plan) -> Vec<u8> {
    let mut b = Bits::default();
    b.u(0, 4); // vps_video_parameter_set_id
    b.flag(true); // vps_base_layer_internal_flag
    b.flag(true); // vps_base_layer_available_flag
    b.u(0, 6); // vps_max_layers_minus1
    b.u(0, 3); // vps_max_sub_layers_minus1
    b.flag(true); // vps_temporal_id_nesting_flag
    b.u(0xffff, 16); // vps_reserved_0xffff_16bits
    profile_tier_level(plan, &mut b);
    sub_layer_ordering(&mut b);
    b.u(0, 6); // vps_max_layer_id
    b.ue(0); // vps_num_layer_sets_minus1
    b.flag(false); // vps_timing_info_present_flag
    b.flag(false); // vps_extension_flag
    b.trailing();
    nal_unit(&header(VPS), b.bytes())
}

/// The sub-layer ordering information: two pictures kept (the one decoded and its reference),
/// none reordered.
fn sub_layer_ordering(b: &mut Bits) {
    b.flag(true); // *_sub_layer_ordering_info_present_flag
    b.ue(1); // max_dec_pic_buffering_minus1
    b.ue(0); // max_num_reorder_pics
    b.ue(0); // max_latency_increase_plus1
}

/// The sequence parameter set as Annex B.
pub(crate) fn sps(plan: &Plan) -> Vec<u8> {
    let t = &plan.tools;
    let [width, height] = plan.coded_extent;
    let mut b = Bits::default();
    b.u(0, 4); // sps_video_parameter_set_id
    b.u(0, 3); // sps_max_sub_layers_minus1
    b.flag(true); // sps_temporal_id_nesting_flag
    profile_tier_level(plan, &mut b);
    b.ue(0); // sps_seq_parameter_set_id
    b.ue(1); // chroma_format_idc: 4:2:0
    b.ue(width);
    b.ue(height);
    let [right, bottom] = crop(plan);
    let cropped = right != 0 || bottom != 0;
    b.flag(cropped);
    if cropped {
        b.ue(0);
        b.ue(right);
        b.ue(0);
        b.ue(bottom);
    }
    b.ue(bit_depth_minus8(plan.codec));
    b.ue(bit_depth_minus8(plan.codec));
    b.ue(u32::from(plan.log2_max_poc_lsb) - 4);
    sub_layer_ordering(&mut b);
    b.ue(u32::from(t.log2_min_cb) - 3);
    b.ue(u32::from(t.log2_ctb - t.log2_min_cb));
    b.ue(u32::from(t.log2_min_tb) - 2);
    b.ue(u32::from(t.log2_max_tb - t.log2_min_tb));
    b.ue(u32::from(t.depth_inter));
    b.ue(u32::from(t.depth_intra));
    b.flag(false); // scaling_list_enabled_flag
    b.flag(t.amp);
    b.flag(t.sao);
    b.flag(false); // pcm_enabled_flag
    // One short-term reference picture set: the picture just before.
    b.ue(1); // num_short_term_ref_pic_sets
    b.ue(1); // num_negative_pics
    b.ue(0); // num_positive_pics
    b.ue(0); // delta_poc_s0_minus1
    b.flag(true); // used_by_curr_pic_s0_flag
    b.flag(false); // long_term_ref_pics_present_flag
    b.flag(t.temporal_mvp);
    b.flag(t.strong_intra_smoothing);
    b.flag(true); // vui_parameters_present_flag
    vui(plan, &mut b);
    b.flag(false); // sps_extension_present_flag
    b.trailing();
    nal_unit(&header(SPS), b.bytes())
}

/// The VUI: the frame rate as timing information and a bitstream restriction.
fn vui(plan: &Plan, b: &mut Bits) {
    let [num, den] = plan.settings.frame_rate;
    aspect(plan, b);
    for _ in 0..3 {
        // overscan, video signal type and chroma location: absent
        b.flag(false);
    }
    b.flag(false); // neutral_chroma_indication_flag
    b.flag(false); // field_seq_flag
    b.flag(false); // frame_field_info_present_flag
    b.flag(false); // default_display_window_flag
    b.flag(true); // vui_timing_info_present_flag
    b.u(den, 32); // vui_num_units_in_tick
    b.u(num, 32); // vui_time_scale
    b.flag(false); // vui_poc_proportional_to_timing_flag
    b.flag(false); // vui_hrd_parameters_present_flag
    b.flag(true); // bitstream_restriction_flag
    b.flag(false); // tiles_fixed_structure_flag
    b.flag(true); // motion_vectors_over_pic_boundaries_flag
    b.flag(true); // restricted_ref_pic_lists_flag
    b.ue(0); // min_spatial_segmentation_idc
    b.ue(2); // max_bytes_per_pic_denom
    b.ue(1); // max_bits_per_min_cu_denom
    b.ue(MV_LENGTH);
    b.ue(MV_LENGTH);
}

/// The picture parameter sets as Annex B: one at a constant QP, else one for every QP or so.
pub(crate) fn pps(plan: &Plan) -> Vec<u8> {
    let count = match plan.settings.rate_control {
        RateControl::ConstantQp(_) => 1,
        RateControl::Cbr(_) | RateControl::Vbr(_) => PPS_COUNT,
    };
    (0..count).flat_map(|id| one_pps(plan, id)).collect()
}

fn one_pps(plan: &Plan, id: u8) -> Vec<u8> {
    let t = &plan.tools;
    let mut b = Bits::default();
    b.ue(u32::from(id)); // pps_pic_parameter_set_id
    b.ue(0); // pps_seq_parameter_set_id
    b.flag(false); // dependent_slice_segments_enabled_flag
    b.flag(false); // output_flag_present_flag
    b.u(0, 3); // num_extra_slice_header_bits
    b.flag(t.sign_data_hiding);
    b.flag(false); // cabac_init_present_flag
    b.ue(0); // num_ref_idx_l0_default_active_minus1
    b.ue(0); // num_ref_idx_l1_default_active_minus1
    b.se(i32::from(pps_qp(plan, id)) - 26);
    b.flag(t.constrained_intra_pred);
    b.flag(t.transform_skip);
    b.flag(t.cu_qp_delta);
    if t.cu_qp_delta {
        b.ue(0); // diff_cu_qp_delta_depth
    }
    b.se(0); // pps_cb_qp_offset
    b.se(0); // pps_cr_qp_offset
    for _ in 0..6 {
        // slice chroma QP offsets, weighted prediction and bi-prediction, transquant bypass,
        // tiles and entropy coding sync: off
        b.flag(false);
    }
    b.flag(false); // pps_loop_filter_across_slices_enabled_flag
    b.flag(false); // deblocking_filter_control_present_flag
    b.flag(false); // pps_scaling_list_data_present_flag
    b.flag(false); // lists_modification_present_flag
    b.ue(0); // log2_parallel_merge_level_minus2
    b.flag(false); // slice_segment_header_extension_present_flag
    b.flag(false); // pps_extension_present_flag
    b.trailing();
    nal_unit(&header(PPS), b.bytes())
}

/// `slice_type` of `picture`: I for an IDR picture, else B or P as the plan says.
pub(crate) fn slice_type(plan: &Plan, picture: &Picture) -> u8 {
    if picture.idr {
        SLICE_I
    } else if plan.low_delay_b {
        SLICE_B
    } else {
        SLICE_P
    }
}

/// The picture order count of `picture`: its place in the segment.
pub(crate) fn poc(picture: &Picture) -> i32 {
    picture.poc / 2
}

/// The slice segment header of `picture`, with its start code and NAL unit header, as the
/// packed slice header carries it, through `byte_alignment()`: the bytes and their length in
/// bits. No emulation prevention bytes: the driver puts them in.
pub(crate) fn slice_header(plan: &Plan, picture: &Picture) -> (Vec<u8>, u32) {
    let t = &plan.tools;
    let mut b = Bits::default();
    b.u(1, 32); // start code
    let [first, second] = header(if picture.idr { IDR_W_RADL } else { TRAIL_R });
    b.u(u32::from(first), 8);
    b.u(u32::from(second), 8);
    b.flag(true); // first_slice_segment_in_pic_flag
    if picture.idr {
        b.flag(false); // no_output_of_prior_pics_flag
    }
    b.ue(u32::from(pps_id(plan))); // slice_pic_parameter_set_id
    let slice_type = slice_type(plan, picture);
    b.ue(u32::from(slice_type));
    if !picture.idr {
        let modulus = 1u32 << plan.log2_max_poc_lsb.min(16);
        b.u(
            u32::try_from(poc(picture)).unwrap_or(0) % modulus,
            u32::from(plan.log2_max_poc_lsb),
        );
        b.flag(true); // short_term_ref_pic_set_sps_flag: the SPS's only set
        if t.temporal_mvp {
            b.flag(true); // slice_temporal_mvp_enabled_flag
        }
    }
    if t.sao {
        b.flag(true); // slice_sao_luma_flag
        b.flag(true); // slice_sao_chroma_flag
    }
    if !picture.idr {
        // One reference in each list in use: the PPS's defaults.
        b.flag(false); // num_ref_idx_active_override_flag
        if slice_type == SLICE_B {
            b.flag(false); // mvd_l1_zero_flag
            if t.temporal_mvp {
                // collocated_from_l0_flag; with one reference, no collocated_ref_idx follows.
                b.flag(true);
            }
        }
        b.ue(u32::from(5 - MERGE_CANDIDATES));
    }
    b.se(i32::from(qp_delta(plan))); // slice_qp_delta
    // byte_alignment(): a one, then zeros to the byte's end.
    b.trailing();
    let bits = u32::try_from(b.len()).unwrap_or(u32::MAX);
    (b.bytes().to_vec(), bits)
}

#[cfg(test)]
mod tests;
