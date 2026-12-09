//! H.265's video and sequence parameter sets in the structures of the Vulkan video headers
//! (`StdVideoH265VideoParameterSet` and `StdVideoH265SequenceParameterSet`), as a decoder's
//! session parameters take them, their pointers left for [`super::sets::StdSets`] to set.
//!
//! What only describes the video (VUI, HRD parameters, timing) is left out, its flags clear:
//! decoding doesn't use it. Every scaling list a set enables is given in full, as sent or as
//! tables 7-5 and 7-6 default it, so a driver applies no rule of its own.

use std::ptr;

use ash::vk::native as std_video;
use pieria_headers::hevc::{
    LongTermRefPicSps, ProfileTierLevel, ScalingLists, ShortTermRps, Sps, SubLayerOrdering, Vps,
};

use super::std_level;

/// The bits of a flags structure with every flag clear.
pub(super) fn clear<const N: usize>() -> std_video::__BindgenBitfieldUnit<[u8; N]> {
    std_video::__BindgenBitfieldUnit::new([0; N])
}

/// A profile, tier and level as the headers take it, with `profile_idc` the profile decoded.
pub(super) fn std_ptl(
    ptl: &ProfileTierLevel,
    profile_idc: u32,
) -> std_video::StdVideoH265ProfileTierLevel {
    let g = ptl.general;
    let mut f = std_video::StdVideoH265ProfileTierLevelFlags {
        _bitfield_align_1: [],
        _bitfield_1: clear(),
        __bindgen_padding_0: [0; 3],
    };
    f.set_general_tier_flag(u32::from(g.tier_flag));
    f.set_general_progressive_source_flag(u32::from(g.progressive_source));
    f.set_general_interlaced_source_flag(u32::from(g.interlaced_source));
    f.set_general_non_packed_constraint_flag(u32::from(g.non_packed_constraint));
    f.set_general_frame_only_constraint_flag(u32::from(g.frame_only_constraint));
    // A level past 6.2 has no name in the headers; the probe refuses a sequence at one, and a
    // video parameter set's level isn't used in decoding.
    let level = std_level(ptl.general_level_idc)
        .unwrap_or(std_video::StdVideoH265LevelIdc_STD_VIDEO_H265_LEVEL_IDC_6_2);
    std_video::StdVideoH265ProfileTierLevel {
        flags: f,
        general_profile_idc: profile_idc,
        general_level_idc: level,
    }
}

/// Each sub-layer's buffering, the highest's repeated past those sent.
pub(super) fn std_buffering(ordering: &[SubLayerOrdering]) -> std_video::StdVideoH265DecPicBufMgr {
    let mut m = std_video::StdVideoH265DecPicBufMgr {
        max_latency_increase_plus1: [0; 7],
        max_dec_pic_buffering_minus1: [0; 7],
        max_num_reorder_pics: [0; 7],
    };
    let last = ordering.last().copied().unwrap_or_default();
    for i in 0..7 {
        let o = ordering.get(i).copied().unwrap_or(last);
        if let Some(v) = m.max_latency_increase_plus1.get_mut(i) {
            *v = o.max_latency_increase_plus1;
        }
        if let Some(v) = m.max_dec_pic_buffering_minus1.get_mut(i) {
            *v = o.max_dec_pic_buffering_minus1;
        }
        if let Some(v) = m.max_num_reorder_pics.get_mut(i) {
            *v = o.max_num_reorder_pics;
        }
    }
    m
}

/// Scaling lists as the headers take them: each in coded order, the 32x32 ones for matrixId 0
/// and 3.
pub(super) fn std_scaling(lists: &ScalingLists) -> std_video::StdVideoH265ScalingLists {
    std_video::StdVideoH265ScalingLists {
        ScalingList4x4: lists.list_4x4,
        ScalingList8x8: lists.list_8x8,
        ScalingList16x16: lists.list_16x16,
        ScalingList32x32: lists.list_32x32,
        ScalingListDCCoef16x16: lists.dc_16x16,
        ScalingListDCCoef32x32: lists.dc_32x32,
    }
}

/// A short-term set as the headers take it: the syntax it was predicted with, if it was, and
/// the pictures 7.4.8 derives, as a set given in full would code them. None where it holds
/// more pictures than the headers' arrays (16 each way), which no sequence H.265 allows does.
pub(super) fn std_short_term(
    set: &ShortTermRps,
) -> Option<std_video::StdVideoH265ShortTermRefPicSet> {
    let mut f = std_video::StdVideoH265ShortTermRefPicSetFlags {
        _bitfield_align_1: [],
        _bitfield_1: clear(),
        __bindgen_padding_0: [0; 3],
    };
    let p = set.inter_ref_pic_set_prediction;
    f.set_inter_ref_pic_set_prediction_flag(u32::from(p.is_some()));
    f.set_delta_rps_sign(u32::from(p.is_some_and(|p| p.delta_rps_sign)));
    let bits = |entries: &[pieria_headers::hevc::RpsEntry]| -> u16 {
        entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.used_by_curr_pic)
            .fold(0, |acc, (i, _)| acc | (1u16 << i))
    };
    let mut s0 = [0u16; 16];
    let mut s1 = [0u16; 16];
    let negative = set.delta_poc_s0_minus1();
    let positive = set.delta_poc_s1_minus1();
    if negative.len() > s0.len() || positive.len() > s1.len() {
        return None;
    }
    s0.iter_mut().zip(&negative).for_each(|(d, v)| *d = *v);
    s1.iter_mut().zip(&positive).for_each(|(d, v)| *d = *v);
    Some(std_video::StdVideoH265ShortTermRefPicSet {
        flags: f,
        delta_idx_minus1: p.map_or(0, |p| u32::from(p.delta_idx_minus1)),
        use_delta_flag: u16::try_from(p.map_or(0, |p| p.use_delta_flag)).ok()?,
        abs_delta_rps_minus1: p.map_or(0, |p| p.abs_delta_rps_minus1),
        used_by_curr_pic_flag: u16::try_from(p.map_or(0, |p| p.used_by_curr_pic_flag)).ok()?,
        used_by_curr_pic_s0_flag: bits(&set.negative),
        used_by_curr_pic_s1_flag: bits(&set.positive),
        reserved1: 0,
        reserved2: 0,
        reserved3: 0,
        num_negative_pics: u8::try_from(negative.len()).ok()?,
        num_positive_pics: u8::try_from(positive.len()).ok()?,
        delta_poc_s0_minus1: s0,
        delta_poc_s1_minus1: s1,
    })
}

/// The sequence's long-term candidates as the headers take them; None past their 32.
pub(super) fn std_long_term(
    pics: &[LongTermRefPicSps],
) -> Option<std_video::StdVideoH265LongTermRefPicsSps> {
    let mut lt = std_video::StdVideoH265LongTermRefPicsSps {
        used_by_curr_pic_lt_sps_flag: 0,
        lt_ref_pic_poc_lsb_sps: [0; 32],
    };
    if pics.len() > lt.lt_ref_pic_poc_lsb_sps.len() {
        return None;
    }
    for ((i, p), lsb) in pics.iter().enumerate().zip(&mut lt.lt_ref_pic_poc_lsb_sps) {
        *lsb = u32::from(p.lt_ref_pic_poc_lsb_sps);
        lt.used_by_curr_pic_lt_sps_flag |= u32::from(p.used_by_curr_pic_lt_sps) << i;
    }
    Some(lt)
}

/// The video parameter set as the headers take it, its pointers left null.
pub(super) fn std_vps(vps: &Vps) -> std_video::StdVideoH265VideoParameterSet {
    let mut f = std_video::StdVideoH265VpsFlags {
        _bitfield_align_1: [],
        _bitfield_1: clear(),
        __bindgen_padding_0: [0; 3],
    };
    f.set_vps_temporal_id_nesting_flag(u32::from(vps.vps_temporal_id_nesting));
    f.set_vps_sub_layer_ordering_info_present_flag(u32::from(
        vps.vps_sub_layer_ordering_info_present,
    ));
    std_video::StdVideoH265VideoParameterSet {
        flags: f,
        vps_video_parameter_set_id: vps.vps_video_parameter_set_id,
        vps_max_sub_layers_minus1: vps.vps_max_sub_layers_minus1,
        reserved1: 0,
        reserved2: 0,
        vps_num_units_in_tick: 0,
        vps_time_scale: 0,
        vps_num_ticks_poc_diff_one_minus1: 0,
        reserved3: 0,
        pDecPicBufMgr: ptr::null(),
        pHrdParameters: ptr::null(),
        pProfileTierLevel: ptr::null(),
    }
}

/// The sequence parameter set's flags. The format was checked to be one without range
/// extension tools (`decode::hevc`), so their flags stay clear.
fn sps_flags(sps: &Sps) -> std_video::StdVideoH265SpsFlags {
    let mut f = std_video::StdVideoH265SpsFlags {
        _bitfield_align_1: [],
        _bitfield_1: clear(),
    };
    f.set_sps_temporal_id_nesting_flag(u32::from(sps.sps_temporal_id_nesting));
    f.set_separate_colour_plane_flag(u32::from(sps.separate_colour_plane));
    f.set_conformance_window_flag(u32::from(sps.conformance_window.is_some()));
    f.set_sps_sub_layer_ordering_info_present_flag(u32::from(
        sps.sps_sub_layer_ordering_info_present,
    ));
    f.set_scaling_list_enabled_flag(u32::from(sps.scaling_list_enabled));
    f.set_sps_scaling_list_data_present_flag(u32::from(sps.scaling_list_enabled));
    f.set_amp_enabled_flag(u32::from(sps.amp_enabled));
    f.set_sample_adaptive_offset_enabled_flag(u32::from(sps.sample_adaptive_offset_enabled));
    f.set_pcm_enabled_flag(u32::from(sps.pcm.is_some()));
    f.set_pcm_loop_filter_disabled_flag(u32::from(
        sps.pcm.is_some_and(|p| p.pcm_loop_filter_disabled),
    ));
    f.set_long_term_ref_pics_present_flag(u32::from(sps.long_term_ref_pics.is_some()));
    f.set_sps_temporal_mvp_enabled_flag(u32::from(sps.sps_temporal_mvp_enabled));
    f.set_strong_intra_smoothing_enabled_flag(u32::from(sps.strong_intra_smoothing_enabled));
    f.set_sps_extension_present_flag(u32::from(sps.range_extension.is_some()));
    f.set_sps_range_extension_flag(u32::from(sps.range_extension.is_some()));
    f
}

/// The sequence parameter set as the headers take it, its pointers left null: [`StdSets`] sets
/// them once the arrays they point to are in place.
pub(super) fn std_sps(sps: &Sps) -> std_video::StdVideoH265SequenceParameterSet {
    let pcm = sps.pcm;
    let [left, right, top, bottom] = sps.conformance_window.unwrap_or([0; 4]);
    let count = |n: usize| u8::try_from(n).unwrap_or(u8::MAX);
    std_video::StdVideoH265SequenceParameterSet {
        flags: sps_flags(sps),
        chroma_format_idc: u32::from(sps.chroma_format_idc),
        pic_width_in_luma_samples: sps.pic_width_in_luma_samples,
        pic_height_in_luma_samples: sps.pic_height_in_luma_samples,
        sps_video_parameter_set_id: sps.sps_video_parameter_set_id,
        sps_max_sub_layers_minus1: sps.sps_max_sub_layers_minus1,
        sps_seq_parameter_set_id: sps.sps_seq_parameter_set_id,
        bit_depth_luma_minus8: sps.bit_depth_luma_minus8,
        bit_depth_chroma_minus8: sps.bit_depth_chroma_minus8,
        log2_max_pic_order_cnt_lsb_minus4: sps.log2_max_pic_order_cnt_lsb_minus4,
        log2_min_luma_coding_block_size_minus3: sps.log2_min_luma_coding_block_size_minus3,
        log2_diff_max_min_luma_coding_block_size: sps.log2_diff_max_min_luma_coding_block_size,
        log2_min_luma_transform_block_size_minus2: sps.log2_min_luma_transform_block_size_minus2,
        log2_diff_max_min_luma_transform_block_size: sps
            .log2_diff_max_min_luma_transform_block_size,
        max_transform_hierarchy_depth_inter: sps.max_transform_hierarchy_depth_inter,
        max_transform_hierarchy_depth_intra: sps.max_transform_hierarchy_depth_intra,
        num_short_term_ref_pic_sets: count(sps.short_term_ref_pic_sets.len()),
        num_long_term_ref_pics_sps: count(sps.long_term_ref_pics.as_ref().map_or(0, Vec::len)),
        pcm_sample_bit_depth_luma_minus1: pcm.map_or(0, |p| p.pcm_sample_bit_depth_luma_minus1),
        pcm_sample_bit_depth_chroma_minus1: pcm.map_or(0, |p| p.pcm_sample_bit_depth_chroma_minus1),
        log2_min_pcm_luma_coding_block_size_minus3: pcm
            .map_or(0, |p| p.log2_min_pcm_luma_coding_block_size_minus3),
        log2_diff_max_min_pcm_luma_coding_block_size: pcm
            .map_or(0, |p| p.log2_diff_max_min_pcm_luma_coding_block_size),
        reserved1: 0,
        reserved2: 0,
        palette_max_size: 0,
        delta_palette_max_predictor_size: 0,
        motion_vector_resolution_control_idc: 0,
        sps_num_palette_predictor_initializers_minus1: 0,
        conf_win_left_offset: left,
        conf_win_right_offset: right,
        conf_win_top_offset: top,
        conf_win_bottom_offset: bottom,
        pProfileTierLevel: ptr::null(),
        pDecPicBufMgr: ptr::null(),
        pScalingLists: ptr::null(),
        pShortTermRefPicSet: ptr::null(),
        pLongTermRefPicsSps: ptr::null(),
        pSequenceParameterSetVui: ptr::null(),
        pPredictorPaletteEntries: ptr::null(),
    }
}
