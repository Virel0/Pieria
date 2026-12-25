//! H.265's parameter sets for the encoder, in the Vulkan video headers' structures
//! (`StdVideoH265VideoParameterSet`, `...SequenceParameterSet`, `...PictureParameterSet`): Main
//! or Main 10, 4:2:0, the planned size cropped by the conformance window, the planned block
//! sizes and tools, one temporal sub-layer, a buffer of two pictures with none reordered, and
//! one short-term reference picture set in the SPS holding the picture before, which each P
//! picture refers to (`StdVideoEncodeH265PictureInfo::short_term_ref_pic_set_idx` 0). The
//! choices are the VA-API encoder's (`pieria-vaapi`'s `encode/hevc.rs`) but for transform depth
//! and asymmetric motion partitions (`crate::encode::h265::tools`); here the driver writes the
//! headers from these structures, and Pieria reads back and checks what it wrote.

use std::ptr;

use ash::vk::native as std_video;

use super::params::clear;
use crate::encode::Plan;
use crate::encode::h265::Tools;

/// `five_minus_max_num_merge_cand`'s five merge candidates, as the VA-API encoder uses.
pub(super) const MERGE_CANDIDATES: u8 = 5;

/// The three parameter sets and what they point to. Pointers go between the members, so it's
/// boxed and linked in place by [`StdSets::new`], and must not move after.
pub(super) struct StdSets {
    ptl: std_video::StdVideoH265ProfileTierLevel,
    buffering: std_video::StdVideoH265DecPicBufMgr,
    vui: std_video::StdVideoH265SequenceParameterSetVui,
    rps: std_video::StdVideoH265ShortTermRefPicSet,
    pub(super) vps: std_video::StdVideoH265VideoParameterSet,
    pub(super) sps: std_video::StdVideoH265SequenceParameterSet,
    pub(super) pps: std_video::StdVideoH265PictureParameterSet,
}

impl StdSets {
    /// The sets for `plan`, which must be an H.265 plan (one with tools).
    pub(super) fn new(plan: &Plan) -> Box<Self> {
        let tools = plan.h265.unwrap_or(Tools {
            log2_ctb: 5,
            log2_min_cb: 3,
            log2_min_tb: 2,
            log2_max_tb: 5,
            depth: 3,
            amp: true,
            sao: false,
            temporal_mvp: false,
        });
        let mut sets = Box::new(Self {
            ptl: ptl(plan),
            buffering: buffering(),
            vui: vui(plan),
            rps: previous_picture(),
            vps: vps(),
            sps: sps(plan, &tools),
            pps: pps(plan),
        });
        sets.vps.pDecPicBufMgr = &sets.buffering;
        sets.vps.pProfileTierLevel = &sets.ptl;
        sets.sps.pProfileTierLevel = &sets.ptl;
        sets.sps.pDecPicBufMgr = &sets.buffering;
        sets.sps.pShortTermRefPicSet = &sets.rps;
        sets.sps.pSequenceParameterSetVui = &sets.vui;
        sets
    }
}

/// Main or Main 10 at the planned level, Main tier, progressive frames only.
fn ptl(plan: &Plan) -> std_video::StdVideoH265ProfileTierLevel {
    let mut flags = std_video::StdVideoH265ProfileTierLevelFlags {
        _bitfield_align_1: [],
        _bitfield_1: clear(),
        __bindgen_padding_0: [0; 3],
    };
    flags.set_general_progressive_source_flag(1);
    flags.set_general_frame_only_constraint_flag(1);
    std_video::StdVideoH265ProfileTierLevel {
        flags,
        general_profile_idc: if plan.codec.ten_bit() {
            std_video::StdVideoH265ProfileIdc_STD_VIDEO_H265_PROFILE_IDC_MAIN_10
        } else {
            std_video::StdVideoH265ProfileIdc_STD_VIDEO_H265_PROFILE_IDC_MAIN
        },
        general_level_idc: plan.level.std,
    }
}

/// Two pictures in the buffer (the one decoded and the one it refers to), none reordered.
fn buffering() -> std_video::StdVideoH265DecPicBufMgr {
    std_video::StdVideoH265DecPicBufMgr {
        max_latency_increase_plus1: [0; 7],
        max_dec_pic_buffering_minus1: [1; 7],
        max_num_reorder_pics: [0; 7],
    }
}

/// The VUI: the frame rate as timing information (E.3.1: a picture every `num_units_in_tick`
/// of `time_scale`), and a bitstream restriction with H.265's largest motion vectors (E.3.1).
fn vui(plan: &Plan) -> std_video::StdVideoH265SequenceParameterSetVui {
    let [num, den] = plan.settings.frame_rate;
    let mut flags = std_video::StdVideoH265SpsVuiFlags {
        _bitfield_align_1: [],
        _bitfield_1: clear(),
        __bindgen_padding_0: 0,
    };
    flags.set_vui_timing_info_present_flag(1);
    flags.set_bitstream_restriction_flag(1);
    flags.set_motion_vectors_over_pic_boundaries_flag(1);
    let shape = plan.settings.sample_aspect_ratio;
    flags.set_aspect_ratio_info_present_flag(u32::from(shape.is_some()));
    let [sar_width, sar_height] = shape.unwrap_or_default();
    std_video::StdVideoH265SequenceParameterSetVui {
        flags,
        aspect_ratio_idc: match shape {
            Some(_) => {
                std_video::StdVideoH265AspectRatioIdc_STD_VIDEO_H265_ASPECT_RATIO_IDC_EXTENDED_SAR
            }
            None => {
                std_video::StdVideoH265AspectRatioIdc_STD_VIDEO_H265_ASPECT_RATIO_IDC_UNSPECIFIED
            }
        },
        sar_width,
        sar_height,
        video_format: 5,
        colour_primaries: 2,
        transfer_characteristics: 2,
        matrix_coeffs: 2,
        chroma_sample_loc_type_top_field: 0,
        chroma_sample_loc_type_bottom_field: 0,
        reserved1: 0,
        reserved2: 0,
        def_disp_win_left_offset: 0,
        def_disp_win_right_offset: 0,
        def_disp_win_top_offset: 0,
        def_disp_win_bottom_offset: 0,
        vui_num_units_in_tick: den,
        vui_time_scale: num,
        vui_num_ticks_poc_diff_one_minus1: 0,
        min_spatial_segmentation_idc: 0,
        reserved3: 0,
        max_bytes_per_pic_denom: 0,
        max_bits_per_min_cu_denom: 0,
        log2_max_mv_length_horizontal: 15,
        log2_max_mv_length_vertical: 15,
        pHrdParameters: ptr::null(),
    }
}

/// The SPS's one short-term set: the picture before (`delta_poc_s0_minus1` 0), used.
fn previous_picture() -> std_video::StdVideoH265ShortTermRefPicSet {
    std_video::StdVideoH265ShortTermRefPicSet {
        flags: std_video::StdVideoH265ShortTermRefPicSetFlags {
            _bitfield_align_1: [],
            _bitfield_1: clear(),
            __bindgen_padding_0: [0; 3],
        },
        delta_idx_minus1: 0,
        use_delta_flag: 0,
        abs_delta_rps_minus1: 0,
        used_by_curr_pic_flag: 0,
        used_by_curr_pic_s0_flag: 1,
        used_by_curr_pic_s1_flag: 0,
        reserved1: 0,
        reserved2: 0,
        reserved3: 0,
        num_negative_pics: 1,
        num_positive_pics: 0,
        delta_poc_s0_minus1: [0; 16],
        delta_poc_s1_minus1: [0; 16],
    }
}

/// The VPS, ID 0, one sub-layer, its pointers left for [`StdSets::new`].
fn vps() -> std_video::StdVideoH265VideoParameterSet {
    let mut flags = std_video::StdVideoH265VpsFlags {
        _bitfield_align_1: [],
        _bitfield_1: clear(),
        __bindgen_padding_0: [0; 3],
    };
    flags.set_vps_temporal_id_nesting_flag(1);
    flags.set_vps_sub_layer_ordering_info_present_flag(1);
    std_video::StdVideoH265VideoParameterSet {
        flags,
        vps_video_parameter_set_id: 0,
        vps_max_sub_layers_minus1: 0,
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

/// The SPS, ID 0: the coded size cropped back to the picture (offsets in units of two samples
/// for 4:2:0, table 6-1), the plan's depth, picture order count field and block sizes,
/// asymmetric motion partitions, SAO and temporal motion vector prediction as the tools say, and
/// the VUI; its pointers left for [`StdSets::new`].
fn sps(plan: &Plan, tools: &Tools) -> std_video::StdVideoH265SequenceParameterSet {
    let [coded_w, coded_h] = plan.coded_extent;
    let right = (coded_w - plan.settings.width) / 2;
    let bottom = (coded_h - plan.settings.height) / 2;
    let mut flags = std_video::StdVideoH265SpsFlags {
        _bitfield_align_1: [],
        _bitfield_1: clear(),
    };
    flags.set_sps_temporal_id_nesting_flag(1);
    flags.set_conformance_window_flag(u32::from(right != 0 || bottom != 0));
    flags.set_sps_sub_layer_ordering_info_present_flag(1);
    flags.set_amp_enabled_flag(u32::from(tools.amp));
    flags.set_sample_adaptive_offset_enabled_flag(u32::from(tools.sao));
    flags.set_sps_temporal_mvp_enabled_flag(u32::from(tools.temporal_mvp));
    flags.set_vui_parameters_present_flag(1);
    let depth = u8::from(plan.codec.ten_bit()) * 2;
    std_video::StdVideoH265SequenceParameterSet {
        flags,
        chroma_format_idc:
            std_video::StdVideoH265ChromaFormatIdc_STD_VIDEO_H265_CHROMA_FORMAT_IDC_420,
        pic_width_in_luma_samples: coded_w,
        pic_height_in_luma_samples: coded_h,
        sps_video_parameter_set_id: 0,
        sps_max_sub_layers_minus1: 0,
        sps_seq_parameter_set_id: 0,
        bit_depth_luma_minus8: depth,
        bit_depth_chroma_minus8: depth,
        log2_max_pic_order_cnt_lsb_minus4: plan.log2_max_poc_lsb - 4,
        log2_min_luma_coding_block_size_minus3: tools.log2_min_cb - 3,
        log2_diff_max_min_luma_coding_block_size: tools.log2_ctb - tools.log2_min_cb,
        log2_min_luma_transform_block_size_minus2: tools.log2_min_tb - 2,
        log2_diff_max_min_luma_transform_block_size: tools.log2_max_tb - tools.log2_min_tb,
        max_transform_hierarchy_depth_inter: tools.depth,
        max_transform_hierarchy_depth_intra: tools.depth,
        num_short_term_ref_pic_sets: 1,
        num_long_term_ref_pics_sps: 0,
        pcm_sample_bit_depth_luma_minus1: 0,
        pcm_sample_bit_depth_chroma_minus1: 0,
        log2_min_pcm_luma_coding_block_size_minus3: 0,
        log2_diff_max_min_pcm_luma_coding_block_size: 0,
        reserved1: 0,
        reserved2: 0,
        palette_max_size: 0,
        delta_palette_max_predictor_size: 0,
        motion_vector_resolution_control_idc: 0,
        sps_num_palette_predictor_initializers_minus1: 0,
        conf_win_left_offset: 0,
        conf_win_right_offset: right,
        conf_win_top_offset: 0,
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

/// The PPS, ID 0: one reference in list 0 by default, the deblocking filter on and adjustable,
/// QP deltas within coding units under rate control (the driver's to use), QP 26 to start from.
fn pps(plan: &Plan) -> std_video::StdVideoH265PictureParameterSet {
    let mut flags = std_video::StdVideoH265PpsFlags {
        _bitfield_align_1: [],
        _bitfield_1: clear(),
    };
    let rate_controlled = plan.max_bitrate > 0;
    flags.set_cu_qp_delta_enabled_flag(u32::from(rate_controlled));
    flags.set_pps_loop_filter_across_slices_enabled_flag(1);
    flags.set_deblocking_filter_control_present_flag(1);
    std_video::StdVideoH265PictureParameterSet {
        flags,
        pps_pic_parameter_set_id: 0,
        pps_seq_parameter_set_id: 0,
        sps_video_parameter_set_id: 0,
        num_extra_slice_header_bits: 0,
        num_ref_idx_l0_default_active_minus1: 0,
        num_ref_idx_l1_default_active_minus1: 0,
        init_qp_minus26: 0,
        diff_cu_qp_delta_depth: 0,
        pps_cb_qp_offset: 0,
        pps_cr_qp_offset: 0,
        pps_beta_offset_div2: 0,
        pps_tc_offset_div2: 0,
        log2_parallel_merge_level_minus2: 0,
        log2_max_transform_skip_block_size_minus2: 0,
        diff_cu_chroma_qp_offset_depth: 0,
        chroma_qp_offset_list_len_minus1: 0,
        cb_qp_offset_list: [0; 6],
        cr_qp_offset_list: [0; 6],
        log2_sao_offset_scale_luma: 0,
        log2_sao_offset_scale_chroma: 0,
        pps_act_y_qp_offset_plus5: 0,
        pps_act_cb_qp_offset_plus5: 0,
        pps_act_cr_qp_offset_plus3: 0,
        pps_num_palette_predictor_initializers: 0,
        luma_bit_depth_entry_minus8: 0,
        chroma_bit_depth_entry_minus8: 0,
        num_tile_columns_minus1: 0,
        num_tile_rows_minus1: 0,
        reserved1: 0,
        reserved2: 0,
        column_width_minus1: [0; 19],
        row_height_minus1: [0; 21],
        reserved3: 0,
        pScalingLists: ptr::null(),
        pPredictorPaletteEntries: ptr::null(),
    }
}
