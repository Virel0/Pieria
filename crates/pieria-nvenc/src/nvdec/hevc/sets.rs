//! What `CUVIDHEVCPICPARAMS` takes from the parameter sets.

use pieria_headers::hevc::{Pps, Sps};

use crate::ffi::cuvid::{HEVC_CURRENT, HEVC_REFERENCES, HEVC_TILES, HevcPicParams};

/// The parameters the sets fix, the picture's own left zero.
pub(super) fn parameters(sps: &Sps, pps: &Pps) -> HevcPicParams {
    let on = u8::from;
    let pcm = sps.pcm;
    let tiles = pps.tiles.as_ref();
    let deblocking = pps.deblocking;
    let count = |sets: usize| u8::try_from(sets).unwrap_or(u8::MAX);
    let samples = |s: u32| i32::try_from(s).unwrap_or(i32::MAX);
    HevcPicParams {
        pic_width_in_luma_samples: samples(sps.pic_width_in_luma_samples),
        pic_height_in_luma_samples: samples(sps.pic_height_in_luma_samples),
        log2_min_luma_coding_block_size_minus3: sps.log2_min_luma_coding_block_size_minus3,
        log2_diff_max_min_luma_coding_block_size: sps.log2_diff_max_min_luma_coding_block_size,
        log2_min_transform_block_size_minus2: sps.log2_min_luma_transform_block_size_minus2,
        log2_diff_max_min_transform_block_size: sps.log2_diff_max_min_luma_transform_block_size,
        pcm_enabled_flag: on(pcm.is_some()),
        log2_min_pcm_luma_coding_block_size_minus3: pcm
            .map_or(0, |p| p.log2_min_pcm_luma_coding_block_size_minus3),
        log2_diff_max_min_pcm_luma_coding_block_size: pcm
            .map_or(0, |p| p.log2_diff_max_min_pcm_luma_coding_block_size),
        pcm_sample_bit_depth_luma_minus1: pcm.map_or(0, |p| p.pcm_sample_bit_depth_luma_minus1),
        pcm_sample_bit_depth_chroma_minus1: pcm.map_or(0, |p| p.pcm_sample_bit_depth_chroma_minus1),
        pcm_loop_filter_disabled_flag: on(pcm.is_some_and(|p| p.pcm_loop_filter_disabled)),
        strong_intra_smoothing_enabled_flag: on(sps.strong_intra_smoothing_enabled),
        max_transform_hierarchy_depth_intra: sps.max_transform_hierarchy_depth_intra,
        max_transform_hierarchy_depth_inter: sps.max_transform_hierarchy_depth_inter,
        amp_enabled_flag: on(sps.amp_enabled),
        separate_colour_plane_flag: on(sps.separate_colour_plane),
        log2_max_pic_order_cnt_lsb_minus4: sps.log2_max_pic_order_cnt_lsb_minus4,
        num_short_term_ref_pic_sets: count(sps.short_term_ref_pic_sets.len()),
        long_term_ref_pics_present_flag: on(sps.long_term_ref_pics.is_some()),
        num_long_term_ref_pics_sps: count(sps.long_term_ref_pics.as_ref().map_or(0, Vec::len)),
        sps_temporal_mvp_enabled_flag: on(sps.sps_temporal_mvp_enabled),
        sample_adaptive_offset_enabled_flag: on(sps.sample_adaptive_offset_enabled),
        scaling_list_enable_flag: on(sps.scaling_list_enabled),
        bit_depth_luma_minus8: sps.bit_depth_luma_minus8,
        bit_depth_chroma_minus8: sps.bit_depth_chroma_minus8,
        dependent_slice_segments_enabled_flag: on(pps.dependent_slice_segments_enabled),
        slice_segment_header_extension_present_flag: on(pps.slice_segment_header_extension_present),
        sign_data_hiding_enabled_flag: on(pps.sign_data_hiding_enabled),
        cu_qp_delta_enabled_flag: on(pps.cu_qp_delta_enabled),
        diff_cu_qp_delta_depth: pps.diff_cu_qp_delta_depth,
        init_qp_minus26: pps.init_qp_minus26,
        pps_cb_qp_offset: pps.pps_cb_qp_offset,
        pps_cr_qp_offset: pps.pps_cr_qp_offset,
        constrained_intra_pred_flag: on(pps.constrained_intra_pred),
        weighted_pred_flag: on(pps.weighted_pred),
        weighted_bipred_flag: on(pps.weighted_bipred),
        transform_skip_enabled_flag: on(pps.transform_skip_enabled),
        transquant_bypass_enabled_flag: on(pps.transquant_bypass_enabled),
        entropy_coding_sync_enabled_flag: on(pps.entropy_coding_sync_enabled),
        log2_parallel_merge_level_minus2: pps.log2_parallel_merge_level_minus2,
        num_extra_slice_header_bits: pps.num_extra_slice_header_bits,
        // Inferred on without tiles (7.4.3.3.1).
        loop_filter_across_tiles_enabled_flag: on(
            tiles.is_none_or(|t| t.loop_filter_across_tiles_enabled)
        ),
        loop_filter_across_slices_enabled_flag: on(pps.pps_loop_filter_across_slices_enabled),
        output_flag_present_flag: on(pps.output_flag_present),
        num_ref_idx_l0_default_active_minus1: pps.num_ref_idx_l0_default_active_minus1,
        num_ref_idx_l1_default_active_minus1: pps.num_ref_idx_l1_default_active_minus1,
        lists_modification_present_flag: on(pps.lists_modification_present),
        cabac_init_present_flag: on(pps.cabac_init_present),
        pps_slice_chroma_qp_offsets_present_flag: on(pps.pps_slice_chroma_qp_offsets_present),
        deblocking_filter_override_enabled_flag: on(
            deblocking.is_some_and(|d| d.deblocking_filter_override_enabled)
        ),
        pps_deblocking_filter_disabled_flag: on(pps.deblocking_filter_disabled()),
        pps_beta_offset_div2: deblocking.map_or(0, |d| d.pps_beta_offset_div2),
        pps_tc_offset_div2: deblocking.map_or(0, |d| d.pps_tc_offset_div2),
        tiles_enabled_flag: on(tiles.is_some()),
        uniform_spacing_flag: on(tiles.is_none_or(|t| t.uniform_spacing)),
        num_tile_columns_minus1: tiles.map_or(0, |t| t.num_tile_columns_minus1),
        num_tile_rows_minus1: tiles.map_or(0, |t| t.num_tile_rows_minus1),
        column_width_minus1: spans(&tiles.map(|t| t.column_widths(sps)).unwrap_or_default()),
        row_height_minus1: spans(&tiles.map(|t| t.row_heights(sps)).unwrap_or_default()),
        ..NONE
    }
}

/// Tile column widths or row heights in coding tree blocks, less one each, whether the spacing is
/// uniform or not: every one but a 22nd row's, which is what's left.
fn spans(spans: &[u32]) -> [u16; HEVC_TILES] {
    let mut out = [0; HEVC_TILES];
    for (o, span) in out.iter_mut().zip(spans) {
        *o = u16::try_from(span.saturating_sub(1)).unwrap_or(u16::MAX);
    }
    out
}

/// Every field zero, and no reference.
const NONE: HevcPicParams = HevcPicParams {
    pic_width_in_luma_samples: 0,
    pic_height_in_luma_samples: 0,
    log2_min_luma_coding_block_size_minus3: 0,
    log2_diff_max_min_luma_coding_block_size: 0,
    log2_min_transform_block_size_minus2: 0,
    log2_diff_max_min_transform_block_size: 0,
    pcm_enabled_flag: 0,
    log2_min_pcm_luma_coding_block_size_minus3: 0,
    log2_diff_max_min_pcm_luma_coding_block_size: 0,
    pcm_sample_bit_depth_luma_minus1: 0,
    pcm_sample_bit_depth_chroma_minus1: 0,
    pcm_loop_filter_disabled_flag: 0,
    strong_intra_smoothing_enabled_flag: 0,
    max_transform_hierarchy_depth_intra: 0,
    max_transform_hierarchy_depth_inter: 0,
    amp_enabled_flag: 0,
    separate_colour_plane_flag: 0,
    log2_max_pic_order_cnt_lsb_minus4: 0,
    num_short_term_ref_pic_sets: 0,
    long_term_ref_pics_present_flag: 0,
    num_long_term_ref_pics_sps: 0,
    sps_temporal_mvp_enabled_flag: 0,
    sample_adaptive_offset_enabled_flag: 0,
    scaling_list_enable_flag: 0,
    irap_pic_flag: 0,
    idr_pic_flag: 0,
    bit_depth_luma_minus8: 0,
    bit_depth_chroma_minus8: 0,
    extension: [0; 14],
    dependent_slice_segments_enabled_flag: 0,
    slice_segment_header_extension_present_flag: 0,
    sign_data_hiding_enabled_flag: 0,
    cu_qp_delta_enabled_flag: 0,
    diff_cu_qp_delta_depth: 0,
    init_qp_minus26: 0,
    pps_cb_qp_offset: 0,
    pps_cr_qp_offset: 0,
    constrained_intra_pred_flag: 0,
    weighted_pred_flag: 0,
    weighted_bipred_flag: 0,
    transform_skip_enabled_flag: 0,
    transquant_bypass_enabled_flag: 0,
    entropy_coding_sync_enabled_flag: 0,
    log2_parallel_merge_level_minus2: 0,
    num_extra_slice_header_bits: 0,
    loop_filter_across_tiles_enabled_flag: 0,
    loop_filter_across_slices_enabled_flag: 0,
    output_flag_present_flag: 0,
    num_ref_idx_l0_default_active_minus1: 0,
    num_ref_idx_l1_default_active_minus1: 0,
    lists_modification_present_flag: 0,
    cabac_init_present_flag: 0,
    pps_slice_chroma_qp_offsets_present_flag: 0,
    deblocking_filter_override_enabled_flag: 0,
    pps_deblocking_filter_disabled_flag: 0,
    pps_beta_offset_div2: 0,
    pps_tc_offset_div2: 0,
    tiles_enabled_flag: 0,
    uniform_spacing_flag: 0,
    num_tile_columns_minus1: 0,
    num_tile_rows_minus1: 0,
    column_width_minus1: [0; HEVC_TILES],
    row_height_minus1: [0; HEVC_TILES],
    range_extension: [0; 28],
    reserved3: [0; 8],
    num_bits_for_short_term_rps_in_slice: 0,
    num_delta_pocs_of_ref_rps_idx: 0,
    num_poc_total_curr: 0,
    num_poc_st_curr_before: 0,
    num_poc_st_curr_after: 0,
    num_poc_lt_curr: 0,
    curr_pic_order_cnt_val: 0,
    ref_pic_idx: [-1; HEVC_REFERENCES],
    pic_order_cnt_val: [0; HEVC_REFERENCES],
    is_long_term: [0; HEVC_REFERENCES],
    ref_pic_set_st_curr_before: [0; HEVC_CURRENT],
    ref_pic_set_st_curr_after: [0; HEVC_CURRENT],
    ref_pic_set_lt_curr: [0; HEVC_CURRENT],
    ref_pic_set_inter_layer: [[0; HEVC_CURRENT]; 2],
    reserved4: [0; 12],
    scaling_list_4x4: [[0; 16]; 6],
    scaling_list_8x8: [[0; 64]; 6],
    scaling_list_16x16: [[0; 64]; 6],
    scaling_list_32x32: [[0; 64]; 2],
    scaling_list_dc_16x16: [0; 6],
    scaling_list_dc_32x32: [0; 2],
};
