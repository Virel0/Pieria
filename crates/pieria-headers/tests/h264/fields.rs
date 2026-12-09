//! Each unit's fields as `trace_headers` names them, in the order the syntax sends them.

use pieria_headers::h264::{
    ListModification, Mmco, PicOrderCntType, Pps, PredWeight, RefPicMarking, SliceHeader,
    SliceKind, Sps, Vui,
};

/// Builds a list of (name, value) pairs.
#[derive(Default)]
struct Fields(Vec<(String, i64)>);

impl Fields {
    fn add(&mut self, name: impl Into<String>, value: impl Into<i64>) {
        self.0.push((name.into(), value.into()));
    }
}

pub fn sps(s: &Sps) -> Vec<(String, i64)> {
    let mut f = Fields::default();
    f.add("profile_idc", s.profile_idc);
    for i in 0..6 {
        f.add(
            format!("constraint_set{i}_flag"),
            (s.constraint_flags >> (7 - i)) & 1,
        );
    }
    f.add("level_idc", s.level_idc);
    f.add("seq_parameter_set_id", s.seq_parameter_set_id);
    if [100, 110, 122, 244].contains(&s.profile_idc) {
        f.add("chroma_format_idc", s.chroma_format_idc);
        if s.chroma_format_idc == 3 {
            f.add("separate_colour_plane_flag", s.separate_colour_plane);
        }
        f.add("bit_depth_luma_minus8", s.bit_depth_luma_minus8);
        f.add("bit_depth_chroma_minus8", s.bit_depth_chroma_minus8);
        f.add(
            "qpprime_y_zero_transform_bypass_flag",
            s.qpprime_y_zero_transform_bypass,
        );
        f.add("seq_scaling_matrix_present_flag", s.scaling.is_some());
    }
    f.add("log2_max_frame_num_minus4", s.log2_max_frame_num_minus4);
    f.add("pic_order_cnt_type", s.pic_order_cnt.idc());
    if let PicOrderCntType::Lsb {
        log2_max_pic_order_cnt_lsb_minus4,
    } = s.pic_order_cnt
    {
        f.add(
            "log2_max_pic_order_cnt_lsb_minus4",
            log2_max_pic_order_cnt_lsb_minus4,
        );
    }
    f.add("max_num_ref_frames", s.max_num_ref_frames);
    f.add(
        "gaps_in_frame_num_allowed_flag",
        s.gaps_in_frame_num_allowed,
    );
    f.add("pic_width_in_mbs_minus1", s.pic_width_in_mbs_minus1);
    f.add(
        "pic_height_in_map_units_minus1",
        s.pic_height_in_map_units_minus1,
    );
    f.add("frame_mbs_only_flag", s.frame_mbs_only);
    if !s.frame_mbs_only {
        f.add("mb_adaptive_frame_field_flag", s.mb_adaptive_frame_field);
    }
    f.add("direct_8x8_inference_flag", s.direct_8x8_inference);
    f.add("frame_cropping_flag", s.crop.is_some());
    let sides = ["left", "right", "top", "bottom"];
    for (side, value) in sides.iter().zip(s.crop.unwrap_or_default()) {
        if s.crop.is_some() {
            f.add(format!("frame_crop_{side}_offset"), value);
        }
    }
    f.add("vui_parameters_present_flag", s.vui.is_some());
    if let Some(v) = &s.vui {
        vui(&mut f, v);
    }
    f.0
}

fn vui(f: &mut Fields, v: &Vui) {
    f.add(
        "chroma_loc_info_present_flag",
        v.chroma_sample_loc.is_some(),
    );
    f.add("timing_info_present_flag", v.timing.is_some());
    if let Some(t) = v.timing {
        f.add("num_units_in_tick", t.num_units_in_tick);
        f.add("time_scale", t.time_scale);
        f.add("fixed_frame_rate_flag", t.fixed_frame_rate);
    }
    for (kind, hrd) in [("nal", &v.nal_hrd), ("vcl", &v.vcl_hrd)] {
        f.add(format!("{kind}_hrd_parameters_present_flag"), hrd.is_some());
        let Some(h) = hrd else { continue };
        f.add(
            "cpb_cnt_minus1",
            i64::try_from(h.schedules.len()).unwrap() - 1,
        );
        f.add("bit_rate_scale", h.bit_rate_scale);
        f.add("cpb_size_scale", h.cpb_size_scale);
        for (i, c) in h.schedules.iter().enumerate() {
            f.add(
                format!("bit_rate_value_minus1[{i}]"),
                c.bit_rate_value_minus1,
            );
            f.add(
                format!("cpb_size_value_minus1[{i}]"),
                c.cpb_size_value_minus1,
            );
            f.add(format!("cbr_flag[{i}]"), c.cbr);
        }
        let lengths = [
            (
                "initial_cpb_removal_delay_length_minus1",
                h.initial_cpb_removal_delay_length_minus1,
            ),
            (
                "cpb_removal_delay_length_minus1",
                h.cpb_removal_delay_length_minus1,
            ),
            (
                "dpb_output_delay_length_minus1",
                h.dpb_output_delay_length_minus1,
            ),
            ("time_offset_length", h.time_offset_length),
        ];
        for (name, value) in lengths {
            f.add(name, value);
        }
    }
    if v.nal_hrd.is_some() || v.vcl_hrd.is_some() {
        f.add("low_delay_hrd_flag", v.low_delay_hrd);
    }
    f.add("pic_struct_present_flag", v.pic_struct_present);
    f.add("bitstream_restriction_flag", v.restriction.is_some());
    if let Some(b) = v.restriction {
        f.add(
            "motion_vectors_over_pic_boundaries_flag",
            b.motion_vectors_over_pic_boundaries,
        );
        f.add("max_bytes_per_pic_denom", b.max_bytes_per_pic_denom);
        f.add("max_bits_per_mb_denom", b.max_bits_per_mb_denom);
        f.add(
            "log2_max_mv_length_horizontal",
            b.log2_max_mv_length_horizontal,
        );
        f.add("log2_max_mv_length_vertical", b.log2_max_mv_length_vertical);
        f.add("max_num_reorder_frames", b.max_num_reorder_frames);
        f.add("max_dec_frame_buffering", b.max_dec_frame_buffering);
    }
}

/// A picture parameter set's fields; `extended` when the trace shows it has the fields after
/// `redundant_pic_cnt_present_flag`.
pub fn pps(p: &Pps, sps: &Sps, extended: bool) -> Vec<(String, i64)> {
    let mut f = Fields::default();
    f.add("pic_parameter_set_id", p.pic_parameter_set_id);
    f.add("seq_parameter_set_id", p.seq_parameter_set_id);
    f.add("entropy_coding_mode_flag", p.entropy_coding_mode);
    let bottom = p.bottom_field_pic_order_in_frame_present;
    f.add("bottom_field_pic_order_in_frame_present_flag", bottom);
    f.add("num_slice_groups_minus1", 0);
    f.add(
        "num_ref_idx_l0_default_active_minus1",
        p.num_ref_idx_l0_default_active_minus1,
    );
    f.add(
        "num_ref_idx_l1_default_active_minus1",
        p.num_ref_idx_l1_default_active_minus1,
    );
    f.add("weighted_pred_flag", p.weighted_pred);
    f.add("weighted_bipred_idc", p.weighted_bipred_idc);
    f.add("pic_init_qp_minus26", p.pic_init_qp_minus26);
    f.add("pic_init_qs_minus26", p.pic_init_qs_minus26);
    f.add("chroma_qp_index_offset", p.chroma_qp_index_offset);
    let deblocking = p.deblocking_filter_control_present;
    f.add("deblocking_filter_control_present_flag", deblocking);
    f.add("constrained_intra_pred_flag", p.constrained_intra_pred);
    f.add(
        "redundant_pic_cnt_present_flag",
        p.redundant_pic_cnt_present,
    );
    if !extended {
        assert!(!p.transform_8x8_mode && p.scaling.is_none());
        assert_eq!(p.second_chroma_qp_index_offset, p.chroma_qp_index_offset);
        return f.0;
    }
    f.add("transform_8x8_mode_flag", p.transform_8x8_mode);
    f.add("pic_scaling_matrix_present_flag", p.scaling.is_some());
    if let Some(m) = p.scaling {
        let chroma_8x8 = if sps.chroma_format_idc == 3 { 6 } else { 2 };
        let lists = 6 + if p.transform_8x8_mode { chroma_8x8 } else { 0 };
        for i in 0..lists {
            f.add(
                format!("pic_scaling_list_present_flag[{i}]"),
                (m.present >> i) & 1,
            );
        }
    }
    f.add(
        "second_chroma_qp_index_offset",
        p.second_chroma_qp_index_offset,
    );
    f.0
}

pub fn slice(s: &SliceHeader, sps: &Sps, pps: &Pps) -> Vec<(String, i64)> {
    let mut f = Fields::default();
    f.add("first_mb_in_slice", s.first_mb_in_slice);
    f.add("slice_type", s.slice_type);
    f.add("pic_parameter_set_id", s.pic_parameter_set_id);
    f.add("frame_num", s.frame_num);
    if !sps.frame_mbs_only {
        f.add("field_pic_flag", s.field_pic);
    }
    if s.idr {
        f.add("idr_pic_id", s.idr_pic_id);
    }
    if sps.pic_order_cnt.idc() == 0 {
        f.add("pic_order_cnt_lsb", s.pic_order_cnt_lsb);
        if pps.bottom_field_pic_order_in_frame_present && !s.field_pic {
            f.add("delta_pic_order_cnt_bottom", s.delta_pic_order_cnt_bottom);
        }
    }
    let kind = s.kind();
    if kind == SliceKind::B {
        f.add("direct_spatial_mv_pred_flag", s.direct_spatial_mv_pred);
    }
    if kind != SliceKind::I {
        f.add(
            "num_ref_idx_active_override_flag",
            s.num_ref_idx_active_override,
        );
        if s.num_ref_idx_active_override {
            f.add(
                "num_ref_idx_l0_active_minus1",
                s.num_ref_idx_l0_active_minus1,
            );
            if kind == SliceKind::B {
                f.add(
                    "num_ref_idx_l1_active_minus1",
                    s.num_ref_idx_l1_active_minus1,
                );
            }
        }
        let mut lists = vec![(0, s.ref_pic_list_modification_l0, &s.modifications_l0)];
        if kind == SliceKind::B {
            lists.push((1, s.ref_pic_list_modification_l1, &s.modifications_l1));
        }
        for (list, flag, steps) in lists {
            f.add(format!("ref_pic_list_modification_flag_l{list}"), flag);
            for step in steps {
                let (idc, name, value) = match *step {
                    ListModification::Subtract(v) => (0, "abs_diff_pic_num_minus1", v),
                    ListModification::Add(v) => (1, "abs_diff_pic_num_minus1", v),
                    ListModification::LongTerm(v) => (2, "long_term_pic_num", v),
                };
                f.add("modification_of_pic_nums_idc", idc);
                f.add(name, value);
            }
            if flag {
                f.add("modification_of_pic_nums_idc", 3);
            }
        }
    }
    if let Some(t) = &s.pred_weight_table {
        f.add("luma_log2_weight_denom", t.luma_log2_weight_denom);
        f.add("chroma_log2_weight_denom", t.chroma_log2_weight_denom);
        for (list, weights) in [(0, &t.l0), (1, &t.l1)] {
            for (i, w) in weights.iter().enumerate() {
                weight_fields(&mut f, list, i, w);
            }
        }
    }
    marking_fields(&mut f, s.dec_ref_pic_marking.as_ref());
    if pps.entropy_coding_mode && kind != SliceKind::I {
        f.add("cabac_init_idc", s.cabac_init_idc);
    }
    f.add("slice_qp_delta", s.slice_qp_delta);
    if pps.deblocking_filter_control_present {
        f.add(
            "disable_deblocking_filter_idc",
            s.disable_deblocking_filter_idc,
        );
        if s.disable_deblocking_filter_idc != 1 {
            f.add("slice_alpha_c0_offset_div2", s.slice_alpha_c0_offset_div2);
            f.add("slice_beta_offset_div2", s.slice_beta_offset_div2);
        }
    }
    f.0
}

fn weight_fields(f: &mut Fields, list: usize, i: usize, w: &PredWeight) {
    f.add(format!("luma_weight_l{list}_flag[{i}]"), w.luma.is_some());
    if let Some((weight, offset)) = w.luma {
        f.add(format!("luma_weight_l{list}[{i}]"), weight);
        f.add(format!("luma_offset_l{list}[{i}]"), offset);
    }
    f.add(
        format!("chroma_weight_l{list}_flag[{i}]"),
        w.chroma.is_some(),
    );
    for (j, (weight, offset)) in w.chroma.unwrap_or_default().into_iter().enumerate() {
        if w.chroma.is_some() {
            f.add(format!("chroma_weight_l{list}[{i}][{j}]"), weight);
            f.add(format!("chroma_offset_l{list}[{i}][{j}]"), offset);
        }
    }
}

fn marking_fields(f: &mut Fields, marking: Option<&RefPicMarking>) {
    match marking {
        None => {}
        Some(RefPicMarking::Idr {
            no_output_of_prior_pics,
            long_term_reference,
        }) => {
            f.add("no_output_of_prior_pics_flag", *no_output_of_prior_pics);
            f.add("long_term_reference_flag", *long_term_reference);
        }
        Some(RefPicMarking::SlidingWindow) => f.add("adaptive_ref_pic_marking_mode_flag", 0),
        Some(RefPicMarking::Adaptive(ops)) => {
            f.add("adaptive_ref_pic_marking_mode_flag", 1);
            for op in ops {
                match *op {
                    Mmco::UnmarkShortTerm(d) => {
                        f.add("memory_management_control_operation", 1);
                        f.add("difference_of_pic_nums_minus1", d);
                    }
                    other => panic!("an operation x264 isn't asked for here: {other:?}"),
                }
            }
            f.add("memory_management_control_operation", 0);
        }
    }
}
