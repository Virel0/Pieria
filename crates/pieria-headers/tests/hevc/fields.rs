//! Each unit's fields as `trace_headers` names them, in the order the syntax sends them. Fields
//! Pieria doesn't keep as sent (the scaling lists' syntax, reserved bits) are left out; the
//! comparison passes over them in the trace.

use pieria_headers::hevc::{
    Hrd, Pps, Profile, ProfileTierLevel, ShortTermRps, Sps, SubLayerOrdering, Vps, Vui,
};

/// Builds a list of (name, value) pairs.
#[derive(Default)]
pub struct Fields(pub Vec<(String, i64)>);

impl Fields {
    pub fn add(&mut self, name: impl Into<String>, value: impl Into<i64>) {
        self.0.push((name.into(), value.into()));
    }
}

fn profile(f: &mut Fields, prefix: &str, suffix: &str, p: &Profile) {
    f.add(format!("{prefix}profile_space{suffix}"), p.profile_space);
    f.add(format!("{prefix}tier_flag{suffix}"), p.tier_flag);
    f.add(format!("{prefix}profile_idc{suffix}"), p.profile_idc);
    for j in 0..32 {
        let flag = (p.compatibility_flags >> (31 - j)) & 1;
        f.add(
            format!("{prefix}profile_compatibility_flag{suffix}[{j}]"),
            flag,
        );
    }
    f.add(
        format!("{prefix}progressive_source_flag{suffix}"),
        p.progressive_source,
    );
    f.add(
        format!("{prefix}interlaced_source_flag{suffix}"),
        p.interlaced_source,
    );
    f.add(
        format!("{prefix}non_packed_constraint_flag{suffix}"),
        p.non_packed_constraint,
    );
    f.add(
        format!("{prefix}frame_only_constraint_flag{suffix}"),
        p.frame_only_constraint,
    );
}

fn ptl(f: &mut Fields, p: &ProfileTierLevel) {
    profile(f, "general_", "", &p.general);
    f.add("general_level_idc", p.general_level_idc);
    for (i, s) in p.sub_layers.iter().enumerate() {
        f.add(
            format!("sub_layer_profile_present_flag[{i}]"),
            s.profile.is_some(),
        );
        f.add(
            format!("sub_layer_level_present_flag[{i}]"),
            s.level_idc.is_some(),
        );
    }
    for (i, s) in p.sub_layers.iter().enumerate() {
        if let Some(p) = &s.profile {
            profile(f, "sub_layer_", &format!("[{i}]"), p);
        }
        if let Some(level) = s.level_idc {
            f.add(format!("sub_layer_level_idc[{i}]"), level);
        }
    }
}

fn ordering(f: &mut Fields, prefix: &str, present: bool, o: &[SubLayerOrdering]) {
    f.add(
        format!("{prefix}_sub_layer_ordering_info_present_flag"),
        present,
    );
    let first = if present { 0 } else { o.len() - 1 };
    for (i, o) in o.iter().enumerate().skip(first) {
        f.add(
            format!("{prefix}_max_dec_pic_buffering_minus1[{i}]"),
            o.max_dec_pic_buffering_minus1,
        );
        f.add(
            format!("{prefix}_max_num_reorder_pics[{i}]"),
            o.max_num_reorder_pics,
        );
        f.add(
            format!("{prefix}_max_latency_increase_plus1[{i}]"),
            o.max_latency_increase_plus1,
        );
    }
}

fn hrd(f: &mut Fields, common: bool, h: &Hrd) {
    if common {
        f.add(
            "nal_hrd_parameters_present_flag",
            h.nal_hrd_parameters_present,
        );
        f.add(
            "vcl_hrd_parameters_present_flag",
            h.vcl_hrd_parameters_present,
        );
        if h.nal_hrd_parameters_present || h.vcl_hrd_parameters_present {
            f.add(
                "sub_pic_hrd_params_present_flag",
                h.sub_pic_hrd_params_present,
            );
            if h.sub_pic_hrd_params_present {
                f.add("tick_divisor_minus2", h.tick_divisor_minus2);
                f.add(
                    "du_cpb_removal_delay_increment_length_minus1",
                    h.du_cpb_removal_delay_increment_length_minus1,
                );
                f.add(
                    "sub_pic_cpb_params_in_pic_timing_sei_flag",
                    h.sub_pic_cpb_params_in_pic_timing_sei,
                );
                f.add(
                    "dpb_output_delay_du_length_minus1",
                    h.dpb_output_delay_du_length_minus1,
                );
            }
            f.add("bit_rate_scale", h.bit_rate_scale);
            f.add("cpb_size_scale", h.cpb_size_scale);
            if h.sub_pic_hrd_params_present {
                f.add("cpb_size_du_scale", h.cpb_size_du_scale);
            }
            f.add(
                "initial_cpb_removal_delay_length_minus1",
                h.initial_cpb_removal_delay_length_minus1,
            );
            f.add(
                "au_cpb_removal_delay_length_minus1",
                h.au_cpb_removal_delay_length_minus1,
            );
            f.add(
                "dpb_output_delay_length_minus1",
                h.dpb_output_delay_length_minus1,
            );
        }
    }
    for (i, s) in h.sub_layers.iter().enumerate() {
        f.add(
            format!("fixed_pic_rate_general_flag[{i}]"),
            s.fixed_pic_rate_general,
        );
        if !s.fixed_pic_rate_general {
            f.add(
                format!("fixed_pic_rate_within_cvs_flag[{i}]"),
                s.fixed_pic_rate_within_cvs,
            );
        }
        if s.fixed_pic_rate_within_cvs {
            f.add(
                format!("elemental_duration_in_tc_minus1[{i}]"),
                s.elemental_duration_in_tc_minus1,
            );
        } else {
            f.add(format!("low_delay_hrd_flag[{i}]"), s.low_delay_hrd);
        }
        if !s.low_delay_hrd {
            f.add(format!("cpb_cnt_minus1[{i}]"), s.cpb_cnt_minus1);
        }
        for (k, c) in s.nal.iter().enumerate().chain(s.vcl.iter().enumerate()) {
            f.add(
                format!("bit_rate_value_minus1[{k}]"),
                c.bit_rate_value_minus1,
            );
            f.add(
                format!("cpb_size_value_minus1[{k}]"),
                c.cpb_size_value_minus1,
            );
            if h.sub_pic_hrd_params_present {
                f.add(
                    format!("cpb_size_du_value_minus1[{k}]"),
                    c.cpb_size_du_value_minus1,
                );
                f.add(
                    format!("bit_rate_du_value_minus1[{k}]"),
                    c.bit_rate_du_value_minus1,
                );
            }
            f.add(format!("cbr_flag[{k}]"), c.cbr);
        }
    }
}

pub fn vps(v: &Vps) -> Vec<(String, i64)> {
    let mut f = Fields::default();
    f.add("vps_video_parameter_set_id", v.vps_video_parameter_set_id);
    f.add("vps_base_layer_internal_flag", v.vps_base_layer_internal);
    f.add("vps_base_layer_available_flag", v.vps_base_layer_available);
    f.add("vps_max_layers_minus1", v.vps_max_layers_minus1);
    f.add("vps_max_sub_layers_minus1", v.vps_max_sub_layers_minus1);
    f.add("vps_temporal_id_nesting_flag", v.vps_temporal_id_nesting);
    ptl(&mut f, &v.profile_tier_level);
    ordering(
        &mut f,
        "vps",
        v.vps_sub_layer_ordering_info_present,
        &v.sub_layer_ordering,
    );
    f.add("vps_max_layer_id", v.vps_max_layer_id);
    f.add("vps_num_layer_sets_minus1", v.vps_num_layer_sets_minus1);
    f.add("vps_timing_info_present_flag", v.timing.is_some());
    if let Some(t) = &v.timing {
        f.add("vps_num_units_in_tick", t.num_units_in_tick);
        f.add("vps_time_scale", t.time_scale);
        f.add(
            "vps_poc_proportional_to_timing_flag",
            t.num_ticks_poc_diff_one_minus1.is_some(),
        );
        if let Some(ticks) = t.num_ticks_poc_diff_one_minus1 {
            f.add("vps_num_ticks_poc_diff_one_minus1", ticks);
        }
        f.add(
            "vps_num_hrd_parameters",
            i64::try_from(t.hrds.len()).unwrap(),
        );
        for h in &t.hrds {
            hrd(&mut f, h.cprms_present, &h.hrd);
        }
    }
    f.add("vps_extension_flag", v.vps_extension);
    f.0
}

/// Set `idx` (of the sequence's `sets`, or after them for a slice's own).
pub fn short_term_set(f: &mut Fields, s: &ShortTermRps, idx: usize, sets: &[ShortTermRps]) {
    if idx != 0 {
        f.add(
            "inter_ref_pic_set_prediction_flag",
            s.inter_ref_pic_set_prediction.is_some(),
        );
    }
    if let Some(inter) = s.inter_ref_pic_set_prediction {
        if idx == sets.len() {
            f.add("delta_idx_minus1", inter.delta_idx_minus1);
        }
        f.add("delta_rps_sign", inter.delta_rps_sign);
        f.add("abs_delta_rps_minus1", inter.abs_delta_rps_minus1);
        let source = &sets[idx - usize::from(inter.delta_idx_minus1) - 1];
        for j in 0..=source.num_delta_pocs() {
            let used = (inter.used_by_curr_pic_flag >> j) & 1;
            f.add(format!("used_by_curr_pic_flag[{j}]"), used);
            if used == 0 {
                f.add(
                    format!("use_delta_flag[{j}]"),
                    (inter.use_delta_flag >> j) & 1,
                );
            }
        }
        return;
    }
    f.add(
        "num_negative_pics",
        i64::try_from(s.negative.len()).unwrap(),
    );
    f.add(
        "num_positive_pics",
        i64::try_from(s.positive.len()).unwrap(),
    );
    for (i, (step, e)) in s
        .delta_poc_s0_minus1()
        .into_iter()
        .zip(&s.negative)
        .enumerate()
    {
        f.add(format!("delta_poc_s0_minus1[{i}]"), step);
        f.add(format!("used_by_curr_pic_s0_flag[{i}]"), e.used_by_curr_pic);
    }
    for (i, (step, e)) in s
        .delta_poc_s1_minus1()
        .into_iter()
        .zip(&s.positive)
        .enumerate()
    {
        f.add(format!("delta_poc_s1_minus1[{i}]"), step);
        f.add(format!("used_by_curr_pic_s1_flag[{i}]"), e.used_by_curr_pic);
    }
}

fn vui(f: &mut Fields, v: &Vui, sub_layers: u8) {
    f.add("aspect_ratio_info_present_flag", v.aspect_ratio.is_some());
    if let Some((idc, w, h)) = v.aspect_ratio {
        f.add("aspect_ratio_idc", idc);
        if idc == 255 {
            f.add("sar_width", w);
            f.add("sar_height", h);
        }
    }
    f.add(
        "overscan_info_present_flag",
        v.overscan_appropriate.is_some(),
    );
    if let Some(a) = v.overscan_appropriate {
        f.add("overscan_appropriate_flag", a);
    }
    f.add("video_signal_type_present_flag", v.signal.is_some());
    if let Some(s) = v.signal {
        f.add("video_format", s.video_format);
        f.add("video_full_range_flag", s.video_full_range);
        f.add(
            "colour_description_present_flag",
            s.colour_description.is_some(),
        );
        if let Some((p, t, m)) = s.colour_description {
            f.add("colour_primaries", p);
            f.add("transfer_characteristics", t);
            f.add("matrix_coefficients", m);
        }
    }
    f.add(
        "chroma_loc_info_present_flag",
        v.chroma_sample_loc.is_some(),
    );
    if let Some((top, bottom)) = v.chroma_sample_loc {
        f.add("chroma_sample_loc_type_top_field", top);
        f.add("chroma_sample_loc_type_bottom_field", bottom);
    }
    f.add(
        "neutral_chroma_indication_flag",
        v.neutral_chroma_indication,
    );
    f.add("field_seq_flag", v.field_seq);
    f.add("frame_field_info_present_flag", v.frame_field_info_present);
    f.add(
        "default_display_window_flag",
        v.default_display_window.is_some(),
    );
    if let Some([l, r, t, b]) = v.default_display_window {
        f.add("def_disp_win_left_offset", l);
        f.add("def_disp_win_right_offset", r);
        f.add("def_disp_win_top_offset", t);
        f.add("def_disp_win_bottom_offset", b);
    }
    f.add("vui_timing_info_present_flag", v.timing.is_some());
    if let Some(t) = &v.timing {
        f.add("vui_num_units_in_tick", t.num_units_in_tick);
        f.add("vui_time_scale", t.time_scale);
        f.add(
            "vui_poc_proportional_to_timing_flag",
            t.num_ticks_poc_diff_one_minus1.is_some(),
        );
        if let Some(ticks) = t.num_ticks_poc_diff_one_minus1 {
            f.add("vui_num_ticks_poc_diff_one_minus1", ticks);
        }
        f.add("vui_hrd_parameters_present_flag", t.hrd.is_some());
        if let Some(h) = &t.hrd {
            assert_eq!(h.sub_layers.len(), usize::from(sub_layers) + 1);
            hrd(f, true, h);
        }
    }
    f.add("bitstream_restriction_flag", v.restriction.is_some());
    if let Some(r) = v.restriction {
        f.add("tiles_fixed_structure_flag", r.tiles_fixed_structure);
        f.add(
            "motion_vectors_over_pic_boundaries_flag",
            r.motion_vectors_over_pic_boundaries,
        );
        f.add("restricted_ref_pic_lists_flag", r.restricted_ref_pic_lists);
        f.add(
            "min_spatial_segmentation_idc",
            r.min_spatial_segmentation_idc,
        );
        f.add("max_bytes_per_pic_denom", r.max_bytes_per_pic_denom);
        f.add("max_bits_per_min_cu_denom", r.max_bits_per_min_cu_denom);
        f.add(
            "log2_max_mv_length_horizontal",
            r.log2_max_mv_length_horizontal,
        );
        f.add("log2_max_mv_length_vertical", r.log2_max_mv_length_vertical);
    }
}

/// From the coding block sizes to PCM.
fn coding(f: &mut Fields, s: &Sps) {
    f.add(
        "log2_min_luma_coding_block_size_minus3",
        s.log2_min_luma_coding_block_size_minus3,
    );
    f.add(
        "log2_diff_max_min_luma_coding_block_size",
        s.log2_diff_max_min_luma_coding_block_size,
    );
    f.add(
        "log2_min_luma_transform_block_size_minus2",
        s.log2_min_luma_transform_block_size_minus2,
    );
    f.add(
        "log2_diff_max_min_luma_transform_block_size",
        s.log2_diff_max_min_luma_transform_block_size,
    );
    f.add(
        "max_transform_hierarchy_depth_inter",
        s.max_transform_hierarchy_depth_inter,
    );
    f.add(
        "max_transform_hierarchy_depth_intra",
        s.max_transform_hierarchy_depth_intra,
    );
    f.add("scaling_list_enabled_flag", s.scaling_list_enabled);
    if s.scaling_list_enabled {
        f.add(
            "sps_scaling_list_data_present_flag",
            s.scaling_list_data.is_some(),
        );
    }
    f.add("amp_enabled_flag", s.amp_enabled);
    f.add(
        "sample_adaptive_offset_enabled_flag",
        s.sample_adaptive_offset_enabled,
    );
    f.add("pcm_enabled_flag", s.pcm.is_some());
    if let Some(p) = s.pcm {
        f.add(
            "pcm_sample_bit_depth_luma_minus1",
            p.pcm_sample_bit_depth_luma_minus1,
        );
        f.add(
            "pcm_sample_bit_depth_chroma_minus1",
            p.pcm_sample_bit_depth_chroma_minus1,
        );
        f.add(
            "log2_min_pcm_luma_coding_block_size_minus3",
            p.log2_min_pcm_luma_coding_block_size_minus3,
        );
        f.add(
            "log2_diff_max_min_pcm_luma_coding_block_size",
            p.log2_diff_max_min_pcm_luma_coding_block_size,
        );
        f.add("pcm_loop_filter_disabled_flag", p.pcm_loop_filter_disabled);
    }
}

pub fn sps(s: &Sps) -> Vec<(String, i64)> {
    let mut f = Fields::default();
    f.add("sps_video_parameter_set_id", s.sps_video_parameter_set_id);
    f.add("sps_max_sub_layers_minus1", s.sps_max_sub_layers_minus1);
    f.add("sps_temporal_id_nesting_flag", s.sps_temporal_id_nesting);
    ptl(&mut f, &s.profile_tier_level);
    f.add("sps_seq_parameter_set_id", s.sps_seq_parameter_set_id);
    f.add("chroma_format_idc", s.chroma_format_idc);
    if s.chroma_format_idc == 3 {
        f.add("separate_colour_plane_flag", s.separate_colour_plane);
    }
    f.add("pic_width_in_luma_samples", s.pic_width_in_luma_samples);
    f.add("pic_height_in_luma_samples", s.pic_height_in_luma_samples);
    f.add("conformance_window_flag", s.conformance_window.is_some());
    if let Some([l, r, t, b]) = s.conformance_window {
        f.add("conf_win_left_offset", l);
        f.add("conf_win_right_offset", r);
        f.add("conf_win_top_offset", t);
        f.add("conf_win_bottom_offset", b);
    }
    f.add("bit_depth_luma_minus8", s.bit_depth_luma_minus8);
    f.add("bit_depth_chroma_minus8", s.bit_depth_chroma_minus8);
    f.add(
        "log2_max_pic_order_cnt_lsb_minus4",
        s.log2_max_pic_order_cnt_lsb_minus4,
    );
    ordering(
        &mut f,
        "sps",
        s.sps_sub_layer_ordering_info_present,
        &s.sub_layer_ordering,
    );
    coding(&mut f, s);
    f.add(
        "num_short_term_ref_pic_sets",
        i64::try_from(s.short_term_ref_pic_sets.len()).unwrap(),
    );
    for (i, set) in s.short_term_ref_pic_sets.iter().enumerate() {
        short_term_set(&mut f, set, i, &s.short_term_ref_pic_sets);
    }
    f.add(
        "long_term_ref_pics_present_flag",
        s.long_term_ref_pics.is_some(),
    );
    if let Some(pics) = &s.long_term_ref_pics {
        f.add(
            "num_long_term_ref_pics_sps",
            i64::try_from(pics.len()).unwrap(),
        );
        for (i, p) in pics.iter().enumerate() {
            f.add(
                format!("lt_ref_pic_poc_lsb_sps[{i}]"),
                p.lt_ref_pic_poc_lsb_sps,
            );
            f.add(
                format!("used_by_curr_pic_lt_sps_flag[{i}]"),
                p.used_by_curr_pic_lt_sps,
            );
        }
    }
    f.add("sps_temporal_mvp_enabled_flag", s.sps_temporal_mvp_enabled);
    f.add(
        "strong_intra_smoothing_enabled_flag",
        s.strong_intra_smoothing_enabled,
    );
    f.add("vui_parameters_present_flag", s.vui.is_some());
    if let Some(v) = &s.vui {
        vui(&mut f, v, s.sps_max_sub_layers_minus1);
    }
    let extended = s.range_extension.is_some() || s.multilayer_extension.is_some();
    f.add("sps_extension_present_flag", extended);
    f.0
}

pub fn pps(p: &Pps) -> Vec<(String, i64)> {
    let mut f = Fields::default();
    f.add("pps_pic_parameter_set_id", p.pps_pic_parameter_set_id);
    f.add("pps_seq_parameter_set_id", p.pps_seq_parameter_set_id);
    f.add(
        "dependent_slice_segments_enabled_flag",
        p.dependent_slice_segments_enabled,
    );
    f.add("output_flag_present_flag", p.output_flag_present);
    f.add("num_extra_slice_header_bits", p.num_extra_slice_header_bits);
    f.add("sign_data_hiding_enabled_flag", p.sign_data_hiding_enabled);
    f.add("cabac_init_present_flag", p.cabac_init_present);
    f.add(
        "num_ref_idx_l0_default_active_minus1",
        p.num_ref_idx_l0_default_active_minus1,
    );
    f.add(
        "num_ref_idx_l1_default_active_minus1",
        p.num_ref_idx_l1_default_active_minus1,
    );
    f.add("init_qp_minus26", p.init_qp_minus26);
    f.add("constrained_intra_pred_flag", p.constrained_intra_pred);
    f.add("transform_skip_enabled_flag", p.transform_skip_enabled);
    f.add("cu_qp_delta_enabled_flag", p.cu_qp_delta_enabled);
    if p.cu_qp_delta_enabled {
        f.add("diff_cu_qp_delta_depth", p.diff_cu_qp_delta_depth);
    }
    f.add("pps_cb_qp_offset", p.pps_cb_qp_offset);
    f.add("pps_cr_qp_offset", p.pps_cr_qp_offset);
    f.add(
        "pps_slice_chroma_qp_offsets_present_flag",
        p.pps_slice_chroma_qp_offsets_present,
    );
    f.add("weighted_pred_flag", p.weighted_pred);
    f.add("weighted_bipred_flag", p.weighted_bipred);
    f.add(
        "transquant_bypass_enabled_flag",
        p.transquant_bypass_enabled,
    );
    f.add("tiles_enabled_flag", p.tiles.is_some());
    f.add(
        "entropy_coding_sync_enabled_flag",
        p.entropy_coding_sync_enabled,
    );
    if let Some(t) = &p.tiles {
        f.add("num_tile_columns_minus1", t.num_tile_columns_minus1);
        f.add("num_tile_rows_minus1", t.num_tile_rows_minus1);
        f.add("uniform_spacing_flag", t.uniform_spacing);
        for (i, w) in t.column_width_minus1.iter().enumerate() {
            f.add(format!("column_width_minus1[{i}]"), *w);
        }
        for (i, h) in t.row_height_minus1.iter().enumerate() {
            f.add(format!("row_height_minus1[{i}]"), *h);
        }
        f.add(
            "loop_filter_across_tiles_enabled_flag",
            t.loop_filter_across_tiles_enabled,
        );
    }
    f.add(
        "pps_loop_filter_across_slices_enabled_flag",
        p.pps_loop_filter_across_slices_enabled,
    );
    f.add(
        "deblocking_filter_control_present_flag",
        p.deblocking.is_some(),
    );
    if let Some(d) = p.deblocking {
        f.add(
            "deblocking_filter_override_enabled_flag",
            d.deblocking_filter_override_enabled,
        );
        f.add(
            "pps_deblocking_filter_disabled_flag",
            d.pps_deblocking_filter_disabled,
        );
        if !d.pps_deblocking_filter_disabled {
            f.add("pps_beta_offset_div2", d.pps_beta_offset_div2);
            f.add("pps_tc_offset_div2", d.pps_tc_offset_div2);
        }
    }
    f.add(
        "pps_scaling_list_data_present_flag",
        p.scaling_list_data.is_some(),
    );
    f.add(
        "lists_modification_present_flag",
        p.lists_modification_present,
    );
    f.add(
        "log2_parallel_merge_level_minus2",
        p.log2_parallel_merge_level_minus2,
    );
    f.add(
        "slice_segment_header_extension_present_flag",
        p.slice_segment_header_extension_present,
    );
    f.add("pps_extension_present_flag", p.range_extension.is_some());
    f.0
}
