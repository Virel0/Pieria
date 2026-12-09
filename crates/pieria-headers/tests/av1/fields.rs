//! Each OBU's fields as `trace_headers` names them, in the order the syntax sends them.
//! Alignment and trailing bits, which `trace_headers` prints too, are passed over by the
//! comparison.

use pieria_headers::av1::{Obu, SequenceHeader};

/// Builds a list of (name, value) pairs.
#[derive(Default)]
pub struct Fields(pub Vec<(String, i64)>);

impl Fields {
    pub fn add(&mut self, name: impl Into<String>, value: impl Into<i64>) {
        self.0.push((name.into(), value.into()));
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
