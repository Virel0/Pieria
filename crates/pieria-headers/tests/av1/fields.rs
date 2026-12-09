//! Each OBU's fields as `trace_headers` names them, in the order the syntax sends them.
//! Fields `trace_headers` prints that Pieria doesn't keep as sent (alignment and trailing bits,
//! the bits of a subexponential code) are passed over by the comparison.

use pieria_headers::av1::{
    FilmGrain, FrameHeader, FrameType, Obu, PRIMARY_REF_NONE, SELECT, SequenceHeader, TileGroup,
};

/// Builds a list of (name, value) pairs.
#[derive(Default)]
pub struct Fields(pub Vec<(String, i64)>);

/// The value of a field that is present but whose value isn't compared.
pub const ANY: i64 = i64::MIN;

impl Fields {
    pub fn add(&mut self, name: impl Into<String>, value: impl Into<i64>) {
        self.0.push((name.into(), value.into()));
    }

    /// A field that is sent, whose value Pieria doesn't keep as sent.
    pub fn sent(&mut self, name: impl Into<String>) {
        self.0.push((name.into(), ANY));
    }
}

pub fn obu_header(o: &Obu<'_>, has_size: bool) -> Vec<(String, i64)> {
    let mut f = Fields::default();
    f.add("obu_forbidden_bit", 0);
    f.add("obu_type", o.obu_type);
    f.add("obu_extension_flag", o.has_extension);
    f.add("obu_has_size_field", has_size);
    f.add("obu_reserved_1bit", 0);
    if o.has_extension {
        f.add("temporal_id", o.temporal_id);
        f.add("spatial_id", o.spatial_id);
        f.add("extension_header_reserved_3bits", 0);
    }
    if has_size {
        f.add("obu_size", i64::try_from(o.payload.len()).unwrap());
    }
    f.0
}

pub fn sequence(s: &SequenceHeader) -> Vec<(String, i64)> {
    let mut f = Fields::default();
    f.add("seq_profile", s.seq_profile);
    f.add("still_picture", s.still_picture);
    f.add(
        "reduced_still_picture_header",
        s.reduced_still_picture_header,
    );
    if s.reduced_still_picture_header {
        f.add("seq_level_idx[0]", s.operating_points[0].seq_level_idx);
    } else {
        points(&mut f, s);
    }
    f.add("frame_width_bits_minus_1", s.frame_width_bits_minus_1);
    f.add("frame_height_bits_minus_1", s.frame_height_bits_minus_1);
    f.add("max_frame_width_minus_1", s.max_frame_width_minus_1);
    f.add("max_frame_height_minus_1", s.max_frame_height_minus_1);
    if !s.reduced_still_picture_header {
        f.add("frame_id_numbers_present_flag", s.frame_id_numbers_present);
    }
    if s.frame_id_numbers_present {
        f.add(
            "delta_frame_id_length_minus_2",
            s.delta_frame_id_length_minus_2,
        );
        f.add(
            "additional_frame_id_length_minus_1",
            s.additional_frame_id_length_minus_1,
        );
    }
    f.add("use_128x128_superblock", s.use_128x128_superblock);
    f.add("enable_filter_intra", s.enable_filter_intra);
    f.add("enable_intra_edge_filter", s.enable_intra_edge_filter);
    if !s.reduced_still_picture_header {
        tools(&mut f, s);
    }
    f.add("enable_superres", s.enable_superres);
    f.add("enable_cdef", s.enable_cdef);
    f.add("enable_restoration", s.enable_restoration);
    colour(&mut f, s);
    f.add("film_grain_params_present", s.film_grain_params_present);
    f.0
}

fn points(f: &mut Fields, s: &SequenceHeader) {
    f.add("timing_info_present_flag", s.timing_info.is_some());
    if let Some(t) = s.timing_info {
        f.add("num_units_in_display_tick", t.num_units_in_display_tick);
        f.add("time_scale", t.time_scale);
        f.add("equal_picture_interval", t.equal_picture_interval);
        if t.equal_picture_interval {
            f.add(
                "num_ticks_per_picture_minus_1",
                t.num_ticks_per_picture_minus_1,
            );
        }
        f.add(
            "decoder_model_info_present_flag",
            s.decoder_model_info.is_some(),
        );
        if let Some(d) = s.decoder_model_info {
            f.add("buffer_delay_length_minus_1", d.buffer_delay_length_minus_1);
            f.add("num_units_in_decoding_tick", d.num_units_in_decoding_tick);
            f.add(
                "buffer_removal_time_length_minus_1",
                d.buffer_removal_time_length_minus_1,
            );
            f.add(
                "frame_presentation_time_length_minus_1",
                d.frame_presentation_time_length_minus_1,
            );
        }
    }
    f.add(
        "initial_display_delay_present_flag",
        s.initial_display_delay_present,
    );
    f.add(
        "operating_points_cnt_minus_1",
        i64::try_from(s.operating_points.len()).unwrap() - 1,
    );
    for (i, p) in s.operating_points.iter().enumerate() {
        f.add(format!("operating_point_idc[{i}]"), p.operating_point_idc);
        f.add(format!("seq_level_idx[{i}]"), p.seq_level_idx);
        if p.seq_level_idx > 7 {
            f.add(format!("seq_tier[{i}]"), p.seq_tier);
        }
        if s.decoder_model_info.is_some() {
            f.add(
                format!("decoder_model_present_for_this_op[{i}]"),
                p.operating_parameters_info.is_some(),
            );
            if let Some(o) = p.operating_parameters_info {
                f.add(format!("decoder_buffer_delay[{i}]"), o.decoder_buffer_delay);
                f.add(format!("encoder_buffer_delay[{i}]"), o.encoder_buffer_delay);
                f.add(format!("low_delay_mode_flag[{i}]"), o.low_delay_mode);
            }
        }
        if s.initial_display_delay_present {
            f.add(
                format!("initial_display_delay_present_for_this_op[{i}]"),
                p.initial_display_delay_minus_1.is_some(),
            );
            if let Some(d) = p.initial_display_delay_minus_1 {
                f.add(format!("initial_display_delay_minus_1[{i}]"), d);
            }
        }
    }
}

fn tools(f: &mut Fields, s: &SequenceHeader) {
    f.add("enable_interintra_compound", s.enable_interintra_compound);
    f.add("enable_masked_compound", s.enable_masked_compound);
    f.add("enable_warped_motion", s.enable_warped_motion);
    f.add("enable_dual_filter", s.enable_dual_filter);
    f.add("enable_order_hint", s.enable_order_hint);
    if s.enable_order_hint {
        f.add("enable_jnt_comp", s.enable_jnt_comp);
        f.add("enable_ref_frame_mvs", s.enable_ref_frame_mvs);
    }
    f.add(
        "seq_choose_screen_content_tools",
        s.seq_choose_screen_content_tools,
    );
    if !s.seq_choose_screen_content_tools {
        f.add(
            "seq_force_screen_content_tools",
            s.seq_force_screen_content_tools,
        );
    }
    if s.seq_force_screen_content_tools > 0 {
        f.add("seq_choose_integer_mv", s.seq_choose_integer_mv);
        if !s.seq_choose_integer_mv {
            f.add("seq_force_integer_mv", s.seq_force_integer_mv);
        }
    }
    if s.enable_order_hint {
        f.add("order_hint_bits_minus_1", s.order_hint_bits_minus_1);
    }
}

fn colour(f: &mut Fields, s: &SequenceHeader) {
    let c = &s.color_config;
    f.add("high_bitdepth", c.high_bitdepth);
    if s.seq_profile == 2 && c.high_bitdepth {
        f.add("twelve_bit", c.twelve_bit);
    }
    if s.seq_profile != 1 {
        f.add("mono_chrome", c.mono_chrome);
    }
    f.add(
        "color_description_present_flag",
        c.color_description_present,
    );
    if c.color_description_present {
        f.add("color_primaries", c.color_primaries);
        f.add("transfer_characteristics", c.transfer_characteristics);
        f.add("matrix_coefficients", c.matrix_coefficients);
    }
    let srgb = (
        c.color_primaries,
        c.transfer_characteristics,
        c.matrix_coefficients,
    ) == (1, 13, 0);
    if c.mono_chrome || !srgb {
        f.add("color_range", c.color_range);
    }
    if c.mono_chrome {
        return;
    }
    if !srgb && s.seq_profile == 2 && c.bit_depth() == 12 {
        f.add("subsampling_x", c.subsampling_x);
        if c.subsampling_x {
            f.add("subsampling_y", c.subsampling_y);
        }
    }
    if !srgb && c.subsampling_x && c.subsampling_y {
        f.add("chroma_sample_position", c.chroma_sample_position);
    }
    f.add("separate_uv_delta_q", c.separate_uv_delta_q);
}

/// A frame header's fields; `s` is the sequence header in force, `prev` the global motion
/// parameters the header's are coded against (`PrevGmParams`).
pub fn frame(h: &FrameHeader, s: &SequenceHeader, prev: &[[i32; 6]; 8]) -> Vec<(String, i64)> {
    let mut f = Fields::default();
    if !s.reduced_still_picture_header {
        f.add("show_existing_frame", h.show_existing_frame);
    }
    if h.show_existing_frame {
        f.add("frame_to_show_map_idx", h.frame_to_show_map_idx);
        if let Some(t) = h.frame_presentation_time {
            f.add("frame_presentation_time", t);
        }
        if s.frame_id_numbers_present {
            f.add("display_frame_id", h.display_frame_id);
        }
        return f.0;
    }
    if !s.reduced_still_picture_header {
        f.add("frame_type", h.frame_type.code());
        f.add("show_frame", h.show_frame);
        if let Some(t) = h.frame_presentation_time {
            f.add("frame_presentation_time", t);
        }
        if !h.show_frame {
            f.add("showable_frame", h.showable_frame);
        }
        if h.frame_type != FrameType::Switch && !(h.frame_type == FrameType::Key && h.show_frame) {
            f.add("error_resilient_mode", h.error_resilient_mode);
        }
    }
    f.add("disable_cdf_update", h.disable_cdf_update);
    if s.seq_force_screen_content_tools == SELECT {
        f.add("allow_screen_content_tools", h.allow_screen_content_tools);
    }
    if h.allow_screen_content_tools && s.seq_force_integer_mv == SELECT {
        // An intra frame reads it, then sets it.
        if h.is_intra() {
            f.sent("force_integer_mv");
        } else {
            f.add("force_integer_mv", h.force_integer_mv);
        }
    }
    if s.frame_id_numbers_present {
        f.add("current_frame_id", h.current_frame_id);
    }
    if h.frame_type != FrameType::Switch && !s.reduced_still_picture_header {
        f.add("frame_size_override_flag", h.frame_size_override_flag);
    }
    if s.enable_order_hint {
        f.add("order_hint", h.order_hint);
    }
    if !h.is_intra() && !h.error_resilient_mode {
        f.add("primary_ref_frame", h.primary_ref_frame);
    }
    if s.decoder_model_info.is_some() {
        f.add(
            "buffer_removal_time_present_flag",
            h.buffer_removal_time_present,
        );
        for (i, t) in h.buffer_removal_time.iter().enumerate() {
            if let Some(t) = t {
                f.add(format!("buffer_removal_time[{i}]"), *t);
            }
        }
    }
    if !(h.frame_type == FrameType::Switch || (h.frame_type == FrameType::Key && h.show_frame)) {
        f.add("refresh_frame_flags", h.refresh_frame_flags);
    }
    if let Some(hints) = h.ref_order_hint {
        for (i, hint) in hints.iter().enumerate() {
            f.add(format!("ref_order_hint[{i}]"), *hint);
        }
    }
    if h.is_intra() {
        size(&mut f, h, s);
        if h.allow_screen_content_tools && h.size.upscaled_width == h.size.frame_width {
            f.add("allow_intrabc", h.allow_intrabc);
        }
    } else {
        inter(&mut f, h, s);
    }
    if !s.reduced_still_picture_header && !h.disable_cdf_update {
        f.add(
            "disable_frame_end_update_cdf",
            h.disable_frame_end_update_cdf,
        );
    }
    tiles(&mut f, h);
    quantization(&mut f, h, s);
    segmentation(&mut f, h);
    deltas(&mut f, h);
    loop_filter(&mut f, h, s);
    cdef(&mut f, h, s);
    restoration(&mut f, h, s);
    modes(&mut f, h, s);
    motion(&mut f, h, prev);
    grain(&mut f, h, s);
    f.0
}

fn size(f: &mut Fields, h: &FrameHeader, s: &SequenceHeader) {
    if h.frame_size_override_flag {
        f.add("frame_width_minus_1", h.size.upscaled_width - 1);
        f.add("frame_height_minus_1", h.size.frame_height - 1);
    }
    superres(f, h, s);
    f.add(
        "render_and_frame_size_different",
        h.size.render_and_frame_size_different,
    );
    if h.size.render_and_frame_size_different {
        f.add("render_width_minus_1", h.size.render_width - 1);
        f.add("render_height_minus_1", h.size.render_height - 1);
    }
}

fn superres(f: &mut Fields, h: &FrameHeader, s: &SequenceHeader) {
    if s.enable_superres {
        f.add("use_superres", h.size.use_superres);
    }
    if h.size.use_superres {
        f.add("coded_denom", h.size.coded_denom);
    }
}

fn inter(f: &mut Fields, h: &FrameHeader, s: &SequenceHeader) {
    if s.enable_order_hint {
        f.add("frame_refs_short_signaling", h.frame_refs_short_signaling);
        if h.frame_refs_short_signaling {
            f.add("last_frame_idx", h.last_frame_idx);
            f.add("gold_frame_idx", h.gold_frame_idx);
        }
    }
    for (i, idx) in h.ref_frame_idx.iter().enumerate() {
        if !h.frame_refs_short_signaling {
            f.add(format!("ref_frame_idx[{i}]"), *idx);
        }
        if s.frame_id_numbers_present {
            f.add(
                format!("delta_frame_id_minus1[{i}]"),
                h.delta_frame_id_minus_1[i],
            );
        }
    }
    if h.frame_size_override_flag && !h.error_resilient_mode {
        let found = h.size.found_ref;
        for i in 0..7u8 {
            f.add(format!("found_ref[{i}]"), found == Some(i));
            if found == Some(i) {
                break;
            }
        }
        if found.is_some() {
            superres(f, h, s);
        } else {
            size(f, h, s);
        }
    } else {
        size(f, h, s);
    }
    if !h.force_integer_mv {
        f.add("allow_high_precision_mv", h.allow_high_precision_mv);
    }
    f.add("is_filter_switchable", h.is_filter_switchable);
    if !h.is_filter_switchable {
        f.add("interpolation_filter", h.interpolation_filter);
    }
    f.add("is_motion_mode_switchable", h.is_motion_mode_switchable);
    if !h.error_resilient_mode && s.enable_ref_frame_mvs {
        f.add("use_ref_frame_mvs", h.use_ref_frame_mvs);
    }
}

fn tiles(f: &mut Fields, h: &FrameHeader) {
    let t = &h.tile_info;
    f.add("uniform_tile_spacing_flag", t.uniform_tile_spacing_flag);
    if t.uniform_tile_spacing_flag {
        f.add("tile_cols_log2", t.tile_cols_log2);
        f.add("tile_rows_log2", t.tile_rows_log2);
    } else {
        for (i, w) in t.width_in_sbs_minus_1.iter().enumerate() {
            f.add(format!("width_in_sbs_minus_1[{i}]"), *w);
        }
        for (i, w) in t.height_in_sbs_minus_1.iter().enumerate() {
            f.add(format!("height_in_sbs_minus_1[{i}]"), *w);
        }
    }
    if t.tile_cols_log2 > 0 || t.tile_rows_log2 > 0 {
        f.add("context_update_tile_id", t.context_update_tile_id);
        f.add("tile_size_bytes_minus1", t.tile_size_bytes_minus_1);
    }
}

fn delta_q(f: &mut Fields, name: &str, value: i8) {
    f.add(format!("{name}.delta_coded"), value != 0);
    if value != 0 {
        f.add(format!("{name}.delta_q"), value);
    }
}

fn quantization(f: &mut Fields, h: &FrameHeader, s: &SequenceHeader) {
    let q = &h.quantization;
    let c = &s.color_config;
    f.add("base_q_idx", q.base_q_idx);
    delta_q(f, "delta_q_y_dc", q.delta_q_y_dc);
    if c.num_planes() > 1 {
        if c.separate_uv_delta_q {
            f.add("diff_uv_delta", q.diff_uv_delta);
        }
        delta_q(f, "delta_q_u_dc", q.delta_q_u_dc);
        delta_q(f, "delta_q_u_ac", q.delta_q_u_ac);
        if q.diff_uv_delta {
            delta_q(f, "delta_q_v_dc", q.delta_q_v_dc);
            delta_q(f, "delta_q_v_ac", q.delta_q_v_ac);
        }
    }
    f.add("using_qmatrix", q.using_qmatrix);
    if q.using_qmatrix {
        f.add("qm_y", q.qm_y);
        f.add("qm_u", q.qm_u);
        if c.separate_uv_delta_q {
            f.add("qm_v", q.qm_v);
        }
    }
}

fn segmentation(f: &mut Fields, h: &FrameHeader) {
    let s = &h.segmentation;
    f.add("segmentation_enabled", s.segmentation_enabled);
    if !s.segmentation_enabled {
        return;
    }
    if h.primary_ref_frame != PRIMARY_REF_NONE {
        f.add("segmentation_update_map", s.segmentation_update_map);
        if s.segmentation_update_map {
            f.add(
                "segmentation_temporal_update",
                s.segmentation_temporal_update,
            );
        }
        f.add("segmentation_update_data", s.segmentation_update_data);
    }
    if s.segmentation_update_data {
        for i in 0..8 {
            for j in 0..8 {
                f.add(
                    format!("feature_enabled[{i}][{j}]"),
                    s.feature_enabled[i][j],
                );
                if s.feature_enabled[i][j] {
                    f.add(format!("feature_value[{i}][{j}]"), s.feature_data[i][j]);
                }
            }
        }
    }
}

fn deltas(f: &mut Fields, h: &FrameHeader) {
    if h.quantization.base_q_idx > 0 {
        f.add("delta_q_present", h.delta_q_present);
    }
    if h.delta_q_present {
        f.add("delta_q_res", h.delta_q_res);
        if !h.allow_intrabc {
            f.add("delta_lf_present", h.delta_lf_present);
        }
        if h.delta_lf_present {
            f.add("delta_lf_res", h.delta_lf_res);
            f.add("delta_lf_multi", h.delta_lf_multi);
        }
    }
}

fn loop_filter(f: &mut Fields, h: &FrameHeader, s: &SequenceHeader) {
    if h.coded_lossless || h.allow_intrabc {
        return;
    }
    let l = &h.loop_filter;
    f.add("loop_filter_level[0]", l.loop_filter_level[0]);
    f.add("loop_filter_level[1]", l.loop_filter_level[1]);
    if s.color_config.num_planes() > 1 && (l.loop_filter_level[0] > 0 || l.loop_filter_level[1] > 0)
    {
        f.add("loop_filter_level[2]", l.loop_filter_level[2]);
        f.add("loop_filter_level[3]", l.loop_filter_level[3]);
    }
    f.add("loop_filter_sharpness", l.loop_filter_sharpness);
    f.add("loop_filter_delta_enabled", l.loop_filter_delta_enabled);
    if l.loop_filter_delta_enabled {
        f.add("loop_filter_delta_update", l.loop_filter_delta_update);
        if l.loop_filter_delta_update {
            for i in 0..8 {
                f.add(format!("update_ref_delta[{i}]"), l.update_ref_delta[i]);
                if l.update_ref_delta[i] {
                    f.add(
                        format!("loop_filter_ref_deltas[{i}]"),
                        l.loop_filter_ref_deltas[i],
                    );
                }
            }
            for i in 0..2 {
                f.add(format!("update_mode_delta[{i}]"), l.update_mode_delta[i]);
                if l.update_mode_delta[i] {
                    f.add(
                        format!("loop_filter_mode_deltas[{i}]"),
                        l.loop_filter_mode_deltas[i],
                    );
                }
            }
        }
    }
}

fn cdef(f: &mut Fields, h: &FrameHeader, s: &SequenceHeader) {
    if h.coded_lossless || h.allow_intrabc || !s.enable_cdef {
        return;
    }
    let c = &h.cdef;
    let coded = |v: u8| if v == 4 { 3 } else { v };
    f.add("cdef_damping_minus_3", c.cdef_damping_minus_3);
    f.add("cdef_bits", c.cdef_bits);
    for i in 0..(1usize << c.cdef_bits) {
        f.add(
            format!("cdef_y_pri_strength[{i}]"),
            c.cdef_y_pri_strength[i],
        );
        f.add(
            format!("cdef_y_sec_strength[{i}]"),
            coded(c.cdef_y_sec_strength[i]),
        );
        if s.color_config.num_planes() > 1 {
            f.add(
                format!("cdef_uv_pri_strength[{i}]"),
                c.cdef_uv_pri_strength[i],
            );
            f.add(
                format!("cdef_uv_sec_strength[{i}]"),
                coded(c.cdef_uv_sec_strength[i]),
            );
        }
    }
}

fn restoration(f: &mut Fields, h: &FrameHeader, s: &SequenceHeader) {
    if h.all_lossless || h.allow_intrabc || !s.enable_restoration {
        return;
    }
    let l = &h.loop_restoration;
    for i in 0..usize::from(s.color_config.num_planes()) {
        f.add(format!("lr_type[{i}]"), l.lr_type[i]);
    }
    if l.uses_lr {
        // trace_headers prints lr_unit_shift and lr_unit_extra_shift as one value.
        f.add(
            "lr_unit_shift",
            u8::from(l.lr_unit_shift) + u8::from(l.lr_unit_extra_shift),
        );
        let c = &s.color_config;
        if c.subsampling_x && c.subsampling_y && l.uses_chroma_lr {
            f.add("lr_uv_shift", l.lr_uv_shift);
        }
    }
}

fn modes(f: &mut Fields, h: &FrameHeader, s: &SequenceHeader) {
    f.add("tx_mode", h.tx_mode);
    if !h.is_intra() {
        f.add("reference_select", h.reference_select);
    }
    if h.skip_mode_frame != [0, 0] {
        f.add("skip_mode_present", h.skip_mode_present);
    }
    if !h.is_intra() && !h.error_resilient_mode && s.enable_warped_motion {
        f.add("allow_warped_motion", h.allow_warped_motion);
    }
    f.add("reduced_tx_set", h.reduced_tx_set);
}

/// `trace_headers` prints each global motion parameter as its subexponential code: the
/// parameter is recentred on the prediction from `prev` (5.9.25 to 5.9.28, run backwards).
fn motion(f: &mut Fields, h: &FrameHeader, prev: &[[i32; 6]; 8]) {
    if h.is_intra() {
        return;
    }
    let g = &h.global_motion;
    for (r, prev) in prev.iter().enumerate().skip(1) {
        let kind = g.gm_type[r];
        f.add(format!("is_global[{r}]"), kind != 0);
        if kind != 0 {
            f.add(format!("is_rot_zoom[{r}]"), kind == 2);
            if kind != 2 {
                f.add(format!("is_translation[{r}]"), kind == 1);
            }
        }
        let order: &[usize] = match kind {
            1 => &[0, 1],
            2 => &[2, 3, 0, 1],
            3 => &[2, 3, 4, 5, 0, 1],
            _ => &[],
        };
        for &i in order {
            let code = subexp_code(
                kind,
                i,
                g.gm_params[r][i],
                prev[i],
                h.allow_high_precision_mv,
            );
            f.add(format!("gm_params[{r}][{i}]"), code);
        }
    }
}

fn grain(f: &mut Fields, h: &FrameHeader, s: &SequenceHeader) {
    if !s.film_grain_params_present || (!h.show_frame && !h.showable_frame) {
        return;
    }
    let g: &FilmGrain = &h.film_grain;
    f.add("apply_grain", g.apply_grain);
    if !g.apply_grain {
        return;
    }
    f.add("grain_seed", g.grain_seed);
    if h.frame_type == FrameType::Inter {
        f.add("update_grain", g.update_grain);
    }
    if !g.update_grain {
        f.add("film_grain_params_ref_idx", g.film_grain_params_ref_idx);
        return;
    }
    let c = &s.color_config;
    f.add("num_y_points", g.num_y_points);
    for i in 0..usize::from(g.num_y_points) {
        f.add(format!("point_y_value[{i}]"), g.point_y_value[i]);
        f.add(format!("point_y_scaling[{i}]"), g.point_y_scaling[i]);
    }
    if !c.mono_chrome {
        f.add("chroma_scaling_from_luma", g.chroma_scaling_from_luma);
    }
    let no_chroma = c.mono_chrome
        || g.chroma_scaling_from_luma
        || (c.subsampling_x && c.subsampling_y && g.num_y_points == 0);
    if !no_chroma {
        f.add("num_cb_points", g.num_cb_points);
        for i in 0..usize::from(g.num_cb_points) {
            f.add(format!("point_cb_value[{i}]"), g.point_cb_value[i]);
            f.add(format!("point_cb_scaling[{i}]"), g.point_cb_scaling[i]);
        }
        f.add("num_cr_points", g.num_cr_points);
        for i in 0..usize::from(g.num_cr_points) {
            f.add(format!("point_cr_value[{i}]"), g.point_cr_value[i]);
            f.add(format!("point_cr_scaling[{i}]"), g.point_cr_scaling[i]);
        }
    }
    f.add("grain_scaling_minus_8", g.grain_scaling_minus_8);
    f.add("ar_coeff_lag", g.ar_coeff_lag);
    let lag = usize::from(g.ar_coeff_lag);
    let luma = 2 * lag * (lag + 1);
    let chroma = luma + usize::from(g.num_y_points > 0);
    if g.num_y_points > 0 {
        for i in 0..luma {
            f.add(
                format!("ar_coeffs_y_plus_128[{i}]"),
                g.ar_coeffs_y_plus_128[i],
            );
        }
    }
    if g.chroma_scaling_from_luma || g.num_cb_points > 0 {
        for i in 0..chroma {
            f.add(
                format!("ar_coeffs_cb_plus_128[{i}]"),
                g.ar_coeffs_cb_plus_128[i],
            );
        }
    }
    if g.chroma_scaling_from_luma || g.num_cr_points > 0 {
        for i in 0..chroma {
            f.add(
                format!("ar_coeffs_cr_plus_128[{i}]"),
                g.ar_coeffs_cr_plus_128[i],
            );
        }
    }
    f.add("ar_coeff_shift_minus_6", g.ar_coeff_shift_minus_6);
    f.add("grain_scale_shift", g.grain_scale_shift);
    if g.num_cb_points > 0 {
        f.add("cb_mult", g.cb_mult);
        f.add("cb_luma_mult", g.cb_luma_mult);
        f.add("cb_offset", g.cb_offset);
    }
    if g.num_cr_points > 0 {
        f.add("cr_mult", g.cr_mult);
        f.add("cr_luma_mult", g.cr_luma_mult);
        f.add("cr_offset", g.cr_offset);
    }
    f.add("overlap_flag", g.overlap_flag);
    f.add("clip_to_restricted_range", g.clip_to_restricted_range);
}

pub fn tile_group(g: &TileGroup, num_tiles: u32) -> Vec<(String, i64)> {
    let mut f = Fields::default();
    if num_tiles > 1 {
        f.add(
            "tile_start_and_end_present_flag",
            g.tile_start_and_end_present_flag,
        );
    }
    if g.tile_start_and_end_present_flag {
        f.add("tg_start", g.tg_start);
        f.add("tg_end", g.tg_end);
    }
    f.0
}

/// The subexponential code `read_global_param` reads for a parameter, from its value and its
/// prediction.
fn subexp_code(kind: u8, idx: usize, value: i32, prev: i32, high_precision: bool) -> i64 {
    let (abs_bits, prec_bits) = match (idx < 2, kind == 1) {
        (true, true) => (
            9 - u32::from(!high_precision),
            3 - u32::from(!high_precision),
        ),
        (true, false) => (12, 6),
        (false, _) => (12, 15),
    };
    let prec_diff = 16 - prec_bits;
    let diagonal = idx % 3 == 2;
    let round = if diagonal { 1i64 << 16 } else { 0 };
    let sub = if diagonal { 1i64 << prec_bits } else { 0 };
    let mx = 1i64 << abs_bits;
    let r = (i64::from(prev) >> prec_diff) - sub;
    let x = (i64::from(value) - round) >> prec_diff;
    let (low, n) = (-mx, 2 * mx + 1);
    let (r, x) = (r - low, x - low);
    if (r << 1) <= n {
        recenter(r, x)
    } else {
        recenter(n - 1 - r, n - 1 - x)
    }
}

/// The inverse of `inverse_recenter( r, v )`.
fn recenter(r: i64, v: i64) -> i64 {
    if v > 2 * r {
        v
    } else if v >= r {
        (v - r) << 1
    } else {
        ((r - v) << 1) - 1
    }
}
