//! H.264's parameter sets in the structures of the Vulkan video headers
//! (`StdVideoH264SequenceParameterSet` and `StdVideoH264PictureParameterSet`), as a decoder's
//! session parameters take them, with the arrays they point to kept alongside.

use std::ptr;

use ash::vk::native as std_video;
use pieria_headers::h264::{PicOrderCntType, Pps, ScalingMatrix, Sps, Vui};

use crate::encode::LEVELS;

/// The bits of a flags structure with every flag clear.
fn clear<const N: usize>() -> std_video::__BindgenBitfieldUnit<[u8; N]> {
    std_video::__BindgenBitfieldUnit::new([0; N])
}

/// `StdVideoH264LevelIdc` for `level_idc`: the level itself, or the next above for level 1b
/// (9, between 1.0 and 1.1), which the headers don't name; None past 6.2.
pub(super) fn std_level(level_idc: u8) -> Option<u32> {
    let level = if level_idc == 9 { 11 } else { level_idc };
    LEVELS
        .iter()
        .zip(0u32..)
        .find(|((idc, ..), _)| *idc >= level)
        .map(|(_, std)| std)
}

/// A scaling matrix as the headers take it: every list the matrix uses marked present, holding
/// the values the fall-back rules gave it (in the order the bitstream codes them), so the
/// driver applies no rule of its own. `lists` is 8 for 4:2:0 (six 4x4 and two 8x8).
fn scaling(matrix: &ScalingMatrix, lists: u32) -> std_video::StdVideoH264ScalingLists {
    std_video::StdVideoH264ScalingLists {
        scaling_list_present_mask: u16::try_from((1u32 << lists) - 1).unwrap_or(u16::MAX),
        use_default_scaling_matrix_mask: 0,
        ScalingList4x4: matrix.lists.list_4x4,
        ScalingList8x8: matrix.lists.list_8x8,
    }
}

/// The video usability information as the headers take it, less the HRD parameters, which
/// decoding doesn't use (their flags stay clear, so the driver reads no pointer to them). The
/// sample aspect ratio is given as `Extended_SAR` with its two numbers, which says the same as
/// any other `aspect_ratio_idc`.
fn std_vui(vui: &Vui) -> std_video::StdVideoH264SequenceParameterSetVui {
    let mut f = std_video::StdVideoH264SpsVuiFlags {
        _bitfield_align_1: [],
        _bitfield_1: clear(),
        __bindgen_padding_0: 0,
    };
    let (sar_width, sar_height) = vui.sample_aspect_ratio.unwrap_or((0, 0));
    f.set_aspect_ratio_info_present_flag(u32::from(vui.sample_aspect_ratio.is_some()));
    let colour = vui.colour;
    f.set_video_signal_type_present_flag(u32::from(colour.is_some()));
    f.set_video_full_range_flag(u32::from(colour.is_some_and(|c| c.full_range)));
    f.set_color_description_present_flag(u32::from(colour.is_some()));
    let (top, bottom) = vui.chroma_sample_loc.unwrap_or((0, 0));
    f.set_chroma_loc_info_present_flag(u32::from(vui.chroma_sample_loc.is_some()));
    f.set_timing_info_present_flag(u32::from(vui.timing.is_some()));
    f.set_fixed_frame_rate_flag(u32::from(vui.timing.is_some_and(|t| t.fixed_frame_rate)));
    f.set_bitstream_restriction_flag(u32::from(vui.restriction.is_some()));
    let restriction = vui.restriction;
    let small = |v: u32| u8::try_from(v).unwrap_or(u8::MAX);
    std_video::StdVideoH264SequenceParameterSetVui {
        flags: f,
        aspect_ratio_idc:
            std_video::StdVideoH264AspectRatioIdc_STD_VIDEO_H264_ASPECT_RATIO_IDC_EXTENDED_SAR,
        sar_width,
        sar_height,
        video_format: 5,
        colour_primaries: colour.map_or(2, |c| c.primaries),
        transfer_characteristics: colour.map_or(2, |c| c.transfer),
        matrix_coefficients: colour.map_or(2, |c| c.matrix),
        num_units_in_tick: vui.timing.map_or(0, |t| t.num_units_in_tick),
        time_scale: vui.timing.map_or(0, |t| t.time_scale),
        max_num_reorder_frames: restriction.map_or(0, |r| small(r.max_num_reorder_frames)),
        max_dec_frame_buffering: restriction.map_or(0, |r| small(r.max_dec_frame_buffering)),
        chroma_sample_loc_type_top_field: small(top),
        chroma_sample_loc_type_bottom_field: small(bottom),
        reserved1: 0,
        pHrdParameters: ptr::null(),
    }
}

/// The sequence parameter set's flags.
fn sps_flags(sps: &Sps) -> std_video::StdVideoH264SpsFlags {
    let mut f = std_video::StdVideoH264SpsFlags {
        _bitfield_align_1: [],
        _bitfield_1: clear(),
        __bindgen_padding_0: 0,
    };
    let constraint = |n: u32| u32::from(sps.constraint_flags >> (7 - n) & 1);
    f.set_constraint_set0_flag(constraint(0));
    f.set_constraint_set1_flag(constraint(1));
    f.set_constraint_set2_flag(constraint(2));
    f.set_constraint_set3_flag(constraint(3));
    f.set_constraint_set4_flag(constraint(4));
    f.set_constraint_set5_flag(constraint(5));
    f.set_direct_8x8_inference_flag(u32::from(sps.direct_8x8_inference));
    f.set_mb_adaptive_frame_field_flag(u32::from(sps.mb_adaptive_frame_field));
    f.set_frame_mbs_only_flag(u32::from(sps.frame_mbs_only));
    let always_zero = matches!(
        sps.pic_order_cnt,
        PicOrderCntType::Cycle {
            delta_pic_order_always_zero: true,
            ..
        }
    );
    f.set_delta_pic_order_always_zero_flag(u32::from(always_zero));
    f.set_separate_colour_plane_flag(u32::from(sps.separate_colour_plane));
    f.set_gaps_in_frame_num_value_allowed_flag(u32::from(sps.gaps_in_frame_num_allowed));
    f.set_qpprime_y_zero_transform_bypass_flag(u32::from(sps.qpprime_y_zero_transform_bypass));
    f.set_frame_cropping_flag(u32::from(sps.crop.is_some()));
    f.set_seq_scaling_matrix_present_flag(u32::from(sps.scaling.is_some()));
    f.set_vui_parameters_present_flag(u32::from(sps.vui.is_some()));
    f
}

/// The sequence parameter set as the headers take it, its pointers left null: [`StdSets`] sets
/// them once the arrays they point to are in place. The format was checked to be 4:2:0 at 8
/// bits (`decode::Format`), and the level to be one the headers name.
fn std_sps(sps: &Sps, level: u32) -> std_video::StdVideoH264SequenceParameterSet {
    let (order_type, non_ref, top_to_bottom, lsb_bits, cycle) = match &sps.pic_order_cnt {
        PicOrderCntType::Lsb {
            log2_max_pic_order_cnt_lsb_minus4,
        } => (0, 0, 0, *log2_max_pic_order_cnt_lsb_minus4, 0),
        PicOrderCntType::Cycle {
            offset_for_non_ref_pic,
            offset_for_top_to_bottom_field,
            offset_for_ref_frame,
            ..
        } => (
            1,
            *offset_for_non_ref_pic,
            *offset_for_top_to_bottom_field,
            0,
            u8::try_from(offset_for_ref_frame.len()).unwrap_or(u8::MAX),
        ),
        PicOrderCntType::FrameNum => (2, 0, 0, 0, 0),
    };
    let [left, right, top, bottom] = sps.crop.unwrap_or([0; 4]);
    std_video::StdVideoH264SequenceParameterSet {
        flags: sps_flags(sps),
        profile_idc: u32::from(sps.profile_idc),
        level_idc: level,
        chroma_format_idc: u32::from(sps.chroma_format_idc),
        seq_parameter_set_id: sps.seq_parameter_set_id,
        bit_depth_luma_minus8: sps.bit_depth_luma_minus8,
        bit_depth_chroma_minus8: sps.bit_depth_chroma_minus8,
        log2_max_frame_num_minus4: sps.log2_max_frame_num_minus4,
        pic_order_cnt_type: order_type,
        offset_for_non_ref_pic: non_ref,
        offset_for_top_to_bottom_field: top_to_bottom,
        log2_max_pic_order_cnt_lsb_minus4: lsb_bits,
        num_ref_frames_in_pic_order_cnt_cycle: cycle,
        max_num_ref_frames: sps.max_num_ref_frames,
        reserved1: 0,
        pic_width_in_mbs_minus1: sps.pic_width_in_mbs_minus1,
        pic_height_in_map_units_minus1: sps.pic_height_in_map_units_minus1,
        frame_crop_left_offset: left,
        frame_crop_right_offset: right,
        frame_crop_top_offset: top,
        frame_crop_bottom_offset: bottom,
        reserved2: 0,
        pOffsetForRefFrame: ptr::null(),
        pScalingLists: ptr::null(),
        pSequenceParameterSetVui: ptr::null(),
    }
}

/// The picture parameter set as the headers take it, its scaling lists' pointer left null.
fn std_pps(pps: &Pps) -> std_video::StdVideoH264PictureParameterSet {
    let mut f = std_video::StdVideoH264PpsFlags {
        _bitfield_align_1: [],
        _bitfield_1: clear(),
        __bindgen_padding_0: [0; 3],
    };
    f.set_transform_8x8_mode_flag(u32::from(pps.transform_8x8_mode));
    f.set_redundant_pic_cnt_present_flag(u32::from(pps.redundant_pic_cnt_present));
    f.set_constrained_intra_pred_flag(u32::from(pps.constrained_intra_pred));
    f.set_deblocking_filter_control_present_flag(u32::from(pps.deblocking_filter_control_present));
    f.set_weighted_pred_flag(u32::from(pps.weighted_pred));
    f.set_bottom_field_pic_order_in_frame_present_flag(u32::from(
        pps.bottom_field_pic_order_in_frame_present,
    ));
    f.set_entropy_coding_mode_flag(u32::from(pps.entropy_coding_mode));
    f.set_pic_scaling_matrix_present_flag(u32::from(pps.scaling.is_some()));
    std_video::StdVideoH264PictureParameterSet {
        flags: f,
        seq_parameter_set_id: pps.seq_parameter_set_id,
        pic_parameter_set_id: pps.pic_parameter_set_id,
        num_ref_idx_l0_default_active_minus1: pps.num_ref_idx_l0_default_active_minus1,
        num_ref_idx_l1_default_active_minus1: pps.num_ref_idx_l1_default_active_minus1,
        weighted_bipred_idc: u32::from(pps.weighted_bipred_idc),
        pic_init_qp_minus26: pps.pic_init_qp_minus26,
        pic_init_qs_minus26: pps.pic_init_qs_minus26,
        chroma_qp_index_offset: pps.chroma_qp_index_offset,
        second_chroma_qp_index_offset: pps.second_chroma_qp_index_offset,
        pScalingLists: ptr::null(),
    }
}

/// Parameter sets in the headers' structures, with every array their pointers name. Once made
/// it isn't changed, so the pointers stay valid for as long as it lives.
pub(super) struct StdSets {
    pub(super) sps: Vec<std_video::StdVideoH264SequenceParameterSet>,
    pub(super) pps: Vec<std_video::StdVideoH264PictureParameterSet>,
    // Pointed to by `sps` and `pps`; filled before any pointer to them is taken, and never
    // changed after.
    sps_lists: Vec<std_video::StdVideoH264ScalingLists>,
    pps_lists: Vec<std_video::StdVideoH264ScalingLists>,
    offsets: Vec<Vec<i32>>,
    vuis: Vec<std_video::StdVideoH264SequenceParameterSetVui>,
}

impl StdSets {
    /// The headers' structures for `sps` and `pps`, each sequence at its level (one the headers
    /// don't name leaves the set out: the probe refuses such a stream).
    pub(super) fn new(sps: &[&Sps], pps: &[&Pps]) -> Self {
        let mut sets = Self {
            sps: Vec::with_capacity(sps.len()),
            pps: Vec::with_capacity(pps.len()),
            sps_lists: Vec::new(),
            pps_lists: Vec::new(),
            offsets: Vec::new(),
            vuis: Vec::new(),
        };
        // Where each set's arrays are: its scaling lists', its cycle's and its VUI's indices.
        let mut sps_arrays = Vec::with_capacity(sps.len());
        for s in sps {
            let Some(level) = std_level(s.level_idc) else {
                continue;
            };
            sets.sps.push(std_sps(s, level));
            let cycle = match &s.pic_order_cnt {
                PicOrderCntType::Cycle {
                    offset_for_ref_frame,
                    ..
                } if !offset_for_ref_frame.is_empty() => {
                    sets.offsets.push(offset_for_ref_frame.clone());
                    Some(sets.offsets.len() - 1)
                }
                _ => None,
            };
            let lists = s.scaling.as_ref().map(|matrix| {
                let count = if s.chroma_format_idc == 3 { 12 } else { 8 };
                sets.sps_lists.push(scaling(matrix, count));
                sets.sps_lists.len() - 1
            });
            let vui = s.vui.as_ref().map(|v| {
                sets.vuis.push(std_vui(v));
                sets.vuis.len() - 1
            });
            sps_arrays.push((lists, cycle, vui));
        }
        let mut pps_arrays = Vec::with_capacity(pps.len());
        for p in pps {
            sets.pps.push(std_pps(p));
            pps_arrays.push(p.scaling.as_ref().map(|matrix| {
                // Six 4x4 lists, then the 8x8 ones only with 8x8 transforms (7.3.2.2).
                let count = if p.transform_8x8_mode { 8 } else { 6 };
                sets.pps_lists.push(scaling(matrix, count));
                sets.pps_lists.len() - 1
            }));
        }
        for (std, (lists, cycle, vui)) in sets.sps.iter_mut().zip(sps_arrays) {
            if let Some(vui) = vui.and_then(|i| sets.vuis.get(i)) {
                std.pSequenceParameterSetVui = vui;
            }
            if let Some(lists) = lists.and_then(|i| sets.sps_lists.get(i)) {
                std.pScalingLists = lists;
            }
            if let Some(cycle) = cycle.and_then(|i| sets.offsets.get(i)) {
                std.pOffsetForRefFrame = cycle.as_ptr();
            }
        }
        for (std, lists) in sets.pps.iter_mut().zip(pps_arrays) {
            if let Some(lists) = lists.and_then(|i| sets.pps_lists.get(i)) {
                std.pScalingLists = lists;
            }
        }
        sets
    }
}

#[cfg(test)]
mod tests;
