//! AV1's headers in Vulkan's structures: the sequence header (`StdVideoAV1SequenceHeader`, with
//! its colour configuration and timing information) and a frame header
//! (`StdVideoDecodeAV1PictureInfo`, with its tile layout, quantization, segmentation, loop
//! filter, CDEF, loop restoration and global motion), each in a box with every structure and
//! array its pointers name, so their addresses don't move while it lives. Film grain is never
//! applied (docs/decisions/gpu-av1-decode.md): its structure is there, zero, for drivers that
//! read it anyway.

use std::ptr;

use ash::vk::native as std_video;
use pieria_headers::av1::{
    Cdef, ColorConfig, FrameHeader, GlobalMotion, LoopFilter, LoopRestoration, Quantization,
    Segmentation, SequenceHeader, TileInfo,
};

/// The bits of a flags structure with every flag clear.
fn clear() -> std_video::__BindgenBitfieldUnit<[u8; 4]> {
    std_video::__BindgenBitfieldUnit::new([0; 4])
}

/// Flags as a bit mask, bit i for entry i.
pub(super) fn mask(flags: &[bool]) -> u8 {
    flags
        .iter()
        .take(8)
        .enumerate()
        .fold(0, |m, (i, &f)| m | (u8::from(f) << i))
}

/// A sequence header as the headers take it, with its colour configuration and timing
/// information beside it.
pub(super) struct StdSequence {
    pub(super) header: std_video::StdVideoAV1SequenceHeader,
    pub(super) color: std_video::StdVideoAV1ColorConfig,
    timing: std_video::StdVideoAV1TimingInfo,
}

/// `seq` as the headers take it.
pub(super) fn std_sequence(seq: &SequenceHeader) -> Box<StdSequence> {
    let mut f = std_video::StdVideoAV1SequenceHeaderFlags {
        _bitfield_align_1: [],
        _bitfield_1: clear(),
    };
    f.set_still_picture(seq.still_picture.into());
    f.set_reduced_still_picture_header(seq.reduced_still_picture_header.into());
    f.set_use_128x128_superblock(seq.use_128x128_superblock.into());
    f.set_enable_filter_intra(seq.enable_filter_intra.into());
    f.set_enable_intra_edge_filter(seq.enable_intra_edge_filter.into());
    f.set_enable_interintra_compound(seq.enable_interintra_compound.into());
    f.set_enable_masked_compound(seq.enable_masked_compound.into());
    f.set_enable_warped_motion(seq.enable_warped_motion.into());
    f.set_enable_dual_filter(seq.enable_dual_filter.into());
    f.set_enable_order_hint(seq.enable_order_hint.into());
    f.set_enable_jnt_comp(seq.enable_jnt_comp.into());
    f.set_enable_ref_frame_mvs(seq.enable_ref_frame_mvs.into());
    f.set_frame_id_numbers_present_flag(seq.frame_id_numbers_present.into());
    f.set_enable_superres(seq.enable_superres.into());
    f.set_enable_cdef(seq.enable_cdef.into());
    f.set_enable_restoration(seq.enable_restoration.into());
    f.set_film_grain_params_present(seq.film_grain_params_present.into());
    f.set_timing_info_present_flag(seq.timing_info.is_some().into());
    f.set_initial_display_delay_present_flag(seq.initial_display_delay_present.into());
    let timing = seq.timing_info.unwrap_or(pieria_headers::av1::TimingInfo {
        num_units_in_display_tick: 0,
        time_scale: 0,
        equal_picture_interval: false,
        num_ticks_per_picture_minus_1: 0,
    });
    let mut timing_flags = std_video::StdVideoAV1TimingInfoFlags {
        _bitfield_align_1: [],
        _bitfield_1: clear(),
    };
    timing_flags.set_equal_picture_interval(timing.equal_picture_interval.into());
    let mut s = Box::new(StdSequence {
        header: std_video::StdVideoAV1SequenceHeader {
            flags: f,
            seq_profile: u32::from(seq.seq_profile),
            frame_width_bits_minus_1: seq.frame_width_bits_minus_1,
            frame_height_bits_minus_1: seq.frame_height_bits_minus_1,
            max_frame_width_minus_1: seq.max_frame_width_minus_1,
            max_frame_height_minus_1: seq.max_frame_height_minus_1,
            delta_frame_id_length_minus_2: seq.delta_frame_id_length_minus_2,
            additional_frame_id_length_minus_1: seq.additional_frame_id_length_minus_1,
            order_hint_bits_minus_1: seq.order_hint_bits_minus_1,
            seq_force_integer_mv: seq.seq_force_integer_mv,
            seq_force_screen_content_tools: seq.seq_force_screen_content_tools,
            reserved1: [0; 5],
            pColorConfig: ptr::null(),
            pTimingInfo: ptr::null(),
        },
        color: std_color(&seq.color_config),
        timing: std_video::StdVideoAV1TimingInfo {
            flags: timing_flags,
            num_units_in_display_tick: timing.num_units_in_display_tick,
            time_scale: timing.time_scale,
            num_ticks_per_picture_minus_1: timing.num_ticks_per_picture_minus_1,
        },
    });
    s.header.pColorConfig = &s.color;
    if seq.timing_info.is_some() {
        s.header.pTimingInfo = &s.timing;
    }
    s
}

/// `color_config( )` as the headers take it.
fn std_color(c: &ColorConfig) -> std_video::StdVideoAV1ColorConfig {
    let mut f = std_video::StdVideoAV1ColorConfigFlags {
        _bitfield_align_1: [],
        _bitfield_1: clear(),
    };
    f.set_mono_chrome(c.mono_chrome.into());
    f.set_color_range(c.color_range.into());
    f.set_separate_uv_delta_q(c.separate_uv_delta_q.into());
    f.set_color_description_present_flag(c.color_description_present.into());
    std_video::StdVideoAV1ColorConfig {
        flags: f,
        BitDepth: c.bit_depth(),
        subsampling_x: c.subsampling_x.into(),
        subsampling_y: c.subsampling_y.into(),
        reserved1: 0,
        color_primaries: c.color_primaries.into(),
        transfer_characteristics: c.transfer_characteristics.into(),
        matrix_coefficients: c.matrix_coefficients.into(),
        chroma_sample_position: c.chroma_sample_position.into(),
    }
}

/// A frame header as the headers take it, with every structure and array its pointers name.
pub(super) struct StdPicture {
    pub(super) info: std_video::StdVideoDecodeAV1PictureInfo,
    pub(super) tiles: std_video::StdVideoAV1TileInfo,
    pub(super) mi_col_starts: Vec<u16>,
    mi_row_starts: Vec<u16>,
    width_in_sbs_minus_1: Vec<u16>,
    height_in_sbs_minus_1: Vec<u16>,
    quantization: std_video::StdVideoAV1Quantization,
    segmentation: std_video::StdVideoAV1Segmentation,
    loop_filter: std_video::StdVideoAV1LoopFilter,
    cdef: std_video::StdVideoAV1CDEF,
    loop_restoration: std_video::StdVideoAV1LoopRestoration,
    global_motion: std_video::StdVideoAV1GlobalMotion,
    film_grain: std_video::StdVideoAV1FilmGrain,
}

/// `h` as the headers take it, without film grain, for a sequence of 128x128 superblocks if
/// `big_superblocks`. Each tile's first column and row (`MiColStarts`, `MiRowStarts`) are given
/// in superblocks, not in the 4x4 blocks AV1 counts them in: AMD's driver decoded frames of
/// several tiles as ffmpeg's decoders did only given superblocks, and NVIDIA's decoded them
/// either way (docs/observations/vulkan-av1-decode.md).
pub(super) fn std_picture(h: &FrameHeader, big_superblocks: bool) -> Box<StdPicture> {
    let t = &h.tile_info;
    // Each tile's start in superblocks (see `std_picture`'s doc). The last entry is the
    // frame's end, `MiCols` or `MiRows`, which needn't fall on a superblock: it counts the
    // superblocks the frame starts, rounded up.
    let shift = if big_superblocks { 5 } else { 4 };
    let narrow = |v: &[u32]| {
        let last = v.len().saturating_sub(1);
        v.iter()
            .enumerate()
            .map(|(i, &x)| {
                let sbs = if i == last {
                    x.div_ceil(1 << shift)
                } else {
                    x >> shift
                };
                u16::try_from(sbs).unwrap_or(u16::MAX)
            })
            .collect()
    };
    let mut p = Box::new(StdPicture {
        info: std_info(h),
        tiles: std_tile_info(t),
        mi_col_starts: narrow(&t.mi_col_starts),
        mi_row_starts: narrow(&t.mi_row_starts),
        width_in_sbs_minus_1: t.width_in_sbs_minus_1.clone(),
        height_in_sbs_minus_1: t.height_in_sbs_minus_1.clone(),
        quantization: std_quantization(&h.quantization),
        segmentation: std_segmentation(&h.segmentation),
        loop_filter: std_loop_filter(&h.loop_filter),
        cdef: std_cdef(&h.cdef),
        loop_restoration: std_loop_restoration(&h.loop_restoration),
        global_motion: std_global_motion(&h.global_motion),
        film_grain: no_grain(),
    });
    // The vectors and structures are in the box and not changed after this, so the pointers
    // stay valid for as long as it lives.
    p.tiles.pMiColStarts = p.mi_col_starts.as_ptr();
    p.tiles.pMiRowStarts = p.mi_row_starts.as_ptr();
    p.tiles.pWidthInSbsMinus1 = p.width_in_sbs_minus_1.as_ptr();
    p.tiles.pHeightInSbsMinus1 = p.height_in_sbs_minus_1.as_ptr();
    p.info.pTileInfo = &p.tiles;
    p.info.pQuantization = &p.quantization;
    p.info.pSegmentation = &p.segmentation;
    p.info.pLoopFilter = &p.loop_filter;
    p.info.pCDEF = &p.cdef;
    p.info.pLoopRestoration = &p.loop_restoration;
    p.info.pGlobalMotion = &p.global_motion;
    p.info.pFilmGrain = &p.film_grain;
    p
}

/// The flags of a frame header; `apply_grain` stays clear.
fn std_picture_flags(h: &FrameHeader) -> std_video::StdVideoDecodeAV1PictureInfoFlags {
    let mut f = std_video::StdVideoDecodeAV1PictureInfoFlags {
        _bitfield_align_1: [],
        _bitfield_1: clear(),
    };
    let (s, lr) = (&h.segmentation, &h.loop_restoration);
    f.set_error_resilient_mode(h.error_resilient_mode.into());
    f.set_disable_cdf_update(h.disable_cdf_update.into());
    f.set_use_superres(h.size.use_superres.into());
    f.set_render_and_frame_size_different(h.size.render_and_frame_size_different.into());
    f.set_allow_screen_content_tools(h.allow_screen_content_tools.into());
    f.set_is_filter_switchable(h.is_filter_switchable.into());
    f.set_force_integer_mv(h.force_integer_mv.into());
    f.set_frame_size_override_flag(h.frame_size_override_flag.into());
    f.set_buffer_removal_time_present_flag(h.buffer_removal_time_present.into());
    f.set_allow_intrabc(h.allow_intrabc.into());
    f.set_frame_refs_short_signaling(h.frame_refs_short_signaling.into());
    f.set_allow_high_precision_mv(h.allow_high_precision_mv.into());
    f.set_is_motion_mode_switchable(h.is_motion_mode_switchable.into());
    f.set_use_ref_frame_mvs(h.use_ref_frame_mvs.into());
    f.set_disable_frame_end_update_cdf(h.disable_frame_end_update_cdf.into());
    f.set_allow_warped_motion(h.allow_warped_motion.into());
    f.set_reduced_tx_set(h.reduced_tx_set.into());
    f.set_reference_select(h.reference_select.into());
    f.set_skip_mode_present(h.skip_mode_present.into());
    f.set_delta_q_present(h.delta_q_present.into());
    f.set_delta_lf_present(h.delta_lf_present.into());
    f.set_delta_lf_multi(h.delta_lf_multi.into());
    f.set_segmentation_enabled(s.segmentation_enabled.into());
    f.set_segmentation_update_map(s.segmentation_update_map.into());
    f.set_segmentation_temporal_update(s.segmentation_temporal_update.into());
    f.set_segmentation_update_data(s.segmentation_update_data.into());
    f.set_UsesLr(lr.uses_lr.into());
    f.set_usesChromaLr(lr.uses_chroma_lr.into());
    f
}

/// The frame header's own values, its pointers left null.
fn std_info(h: &FrameHeader) -> std_video::StdVideoDecodeAV1PictureInfo {
    let mut expected = [0u32; 8];
    for (e, &id) in expected.iter_mut().zip(&h.expected_frame_id) {
        *e = id;
    }
    std_video::StdVideoDecodeAV1PictureInfo {
        flags: std_picture_flags(h),
        frame_type: u32::from(h.frame_type.code()),
        current_frame_id: h.current_frame_id,
        OrderHint: h.order_hint,
        primary_ref_frame: h.primary_ref_frame,
        refresh_frame_flags: h.refresh_frame_flags,
        reserved1: 0,
        interpolation_filter: u32::from(h.interpolation_filter),
        TxMode: u32::from(h.tx_mode),
        delta_q_res: h.delta_q_res,
        delta_lf_res: h.delta_lf_res,
        SkipModeFrame: h.skip_mode_frame,
        coded_denom: h.size.coded_denom,
        reserved2: [0; 3],
        OrderHints: h.order_hints,
        expectedFrameId: expected,
        pTileInfo: ptr::null(),
        pQuantization: ptr::null(),
        pSegmentation: ptr::null(),
        pLoopFilter: ptr::null(),
        pCDEF: ptr::null(),
        pLoopRestoration: ptr::null(),
        pGlobalMotion: ptr::null(),
        pFilmGrain: ptr::null(),
    }
}

/// `tile_info( )`, its arrays' pointers left null.
fn std_tile_info(t: &TileInfo) -> std_video::StdVideoAV1TileInfo {
    let mut f = std_video::StdVideoAV1TileInfoFlags {
        _bitfield_align_1: [],
        _bitfield_1: clear(),
    };
    f.set_uniform_tile_spacing_flag(t.uniform_tile_spacing_flag.into());
    std_video::StdVideoAV1TileInfo {
        flags: f,
        TileCols: u8::try_from(t.tile_cols).unwrap_or(u8::MAX),
        TileRows: u8::try_from(t.tile_rows).unwrap_or(u8::MAX),
        context_update_tile_id: t.context_update_tile_id,
        tile_size_bytes_minus_1: t.tile_size_bytes_minus_1,
        reserved1: [0; 7],
        pMiColStarts: ptr::null(),
        pMiRowStarts: ptr::null(),
        pWidthInSbsMinus1: ptr::null(),
        pHeightInSbsMinus1: ptr::null(),
    }
}

fn std_quantization(q: &Quantization) -> std_video::StdVideoAV1Quantization {
    let mut f = std_video::StdVideoAV1QuantizationFlags {
        _bitfield_align_1: [],
        _bitfield_1: clear(),
    };
    f.set_using_qmatrix(q.using_qmatrix.into());
    f.set_diff_uv_delta(q.diff_uv_delta.into());
    std_video::StdVideoAV1Quantization {
        flags: f,
        base_q_idx: q.base_q_idx,
        DeltaQYDc: q.delta_q_y_dc,
        DeltaQUDc: q.delta_q_u_dc,
        DeltaQUAc: q.delta_q_u_ac,
        DeltaQVDc: q.delta_q_v_dc,
        DeltaQVAc: q.delta_q_v_ac,
        qm_y: q.qm_y,
        qm_u: q.qm_u,
        qm_v: q.qm_v,
    }
}

fn std_segmentation(s: &Segmentation) -> std_video::StdVideoAV1Segmentation {
    std_video::StdVideoAV1Segmentation {
        FeatureEnabled: s.feature_enabled.map(|features| mask(&features)),
        FeatureData: s.feature_data,
    }
}

fn std_loop_filter(l: &LoopFilter) -> std_video::StdVideoAV1LoopFilter {
    let mut f = std_video::StdVideoAV1LoopFilterFlags {
        _bitfield_align_1: [],
        _bitfield_1: clear(),
    };
    f.set_loop_filter_delta_enabled(l.loop_filter_delta_enabled.into());
    f.set_loop_filter_delta_update(l.loop_filter_delta_update.into());
    std_video::StdVideoAV1LoopFilter {
        flags: f,
        loop_filter_level: l.loop_filter_level,
        loop_filter_sharpness: l.loop_filter_sharpness,
        update_ref_delta: mask(&l.update_ref_delta),
        loop_filter_ref_deltas: l.loop_filter_ref_deltas,
        update_mode_delta: mask(&l.update_mode_delta),
        loop_filter_mode_deltas: l.loop_filter_mode_deltas,
    }
}

/// A secondary CDEF strength as coded: 0 to 3, where the headers' 4 (which 5.9.19 makes of a
/// coded 3) is 3 again. Both NVIDIA's and AMD's drivers filtered frames with a strength of 4 as
/// ffmpeg's decoders didn't until given the coded value
/// (docs/observations/vulkan-av1-decode.md).
fn coded_sec_strength(strength: u8) -> u8 {
    if strength == 4 { 3 } else { strength }
}

fn std_cdef(c: &Cdef) -> std_video::StdVideoAV1CDEF {
    std_video::StdVideoAV1CDEF {
        cdef_damping_minus_3: c.cdef_damping_minus_3,
        cdef_bits: c.cdef_bits,
        cdef_y_pri_strength: c.cdef_y_pri_strength,
        cdef_y_sec_strength: c.cdef_y_sec_strength.map(coded_sec_strength),
        cdef_uv_pri_strength: c.cdef_uv_pri_strength,
        cdef_uv_sec_strength: c.cdef_uv_sec_strength.map(coded_sec_strength),
    }
}

/// A loop restoration unit's size as the headers take it: its base 2 logarithm less 5, so 1,
/// 2 or 3 for 64, 128 or 256 samples. Both drivers restored frames as ffmpeg's decoders did
/// only given this, not the size itself (docs/observations/vulkan-av1-decode.md).
fn restoration_size(samples: u16) -> u16 {
    u16::try_from(samples.max(32).ilog2()).unwrap_or(5) - 5
}

fn std_loop_restoration(l: &LoopRestoration) -> std_video::StdVideoAV1LoopRestoration {
    std_video::StdVideoAV1LoopRestoration {
        FrameRestorationType: l.frame_restoration_type.map(u32::from),
        LoopRestorationSize: l.loop_restoration_size.map(restoration_size),
    }
}

fn std_global_motion(g: &GlobalMotion) -> std_video::StdVideoAV1GlobalMotion {
    std_video::StdVideoAV1GlobalMotion {
        GmType: g.gm_type,
        gm_params: g.gm_params,
    }
}

/// Film grain parameters of no grain.
fn no_grain() -> std_video::StdVideoAV1FilmGrain {
    std_video::StdVideoAV1FilmGrain {
        flags: std_video::StdVideoAV1FilmGrainFlags {
            _bitfield_align_1: [],
            _bitfield_1: clear(),
        },
        grain_scaling_minus_8: 0,
        ar_coeff_lag: 0,
        ar_coeff_shift_minus_6: 0,
        grain_scale_shift: 0,
        grain_seed: 0,
        film_grain_params_ref_idx: 0,
        num_y_points: 0,
        point_y_value: [0; 14],
        point_y_scaling: [0; 14],
        num_cb_points: 0,
        point_cb_value: [0; 10],
        point_cb_scaling: [0; 10],
        num_cr_points: 0,
        point_cr_value: [0; 10],
        point_cr_scaling: [0; 10],
        ar_coeffs_y_plus_128: [0; 24],
        ar_coeffs_cb_plus_128: [0; 25],
        ar_coeffs_cr_plus_128: [0; 25],
        cb_mult: 0,
        cb_luma_mult: 0,
        cb_offset: 0,
        cr_mult: 0,
        cr_luma_mult: 0,
        cr_offset: 0,
    }
}
