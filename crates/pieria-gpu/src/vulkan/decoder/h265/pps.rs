//! H.265's picture parameter set in the structure of the Vulkan video headers
//! (`StdVideoH265PictureParameterSet`).

use std::ptr;

use ash::vk::native as std_video;
use pieria_headers::hevc::{Pps, Sps};

use super::parameter_sets::clear;

/// The picture parameter set's flags. The format was checked to be one without range extension
/// tools (`decode::hevc`), so their flags stay clear.
fn pps_flags(pps: &Pps) -> std_video::StdVideoH265PpsFlags {
    let mut f = std_video::StdVideoH265PpsFlags {
        _bitfield_align_1: [],
        _bitfield_1: clear(),
    };
    let tiles = pps.tiles.as_ref();
    let deblocking = pps.deblocking;
    f.set_dependent_slice_segments_enabled_flag(u32::from(pps.dependent_slice_segments_enabled));
    f.set_output_flag_present_flag(u32::from(pps.output_flag_present));
    f.set_sign_data_hiding_enabled_flag(u32::from(pps.sign_data_hiding_enabled));
    f.set_cabac_init_present_flag(u32::from(pps.cabac_init_present));
    f.set_constrained_intra_pred_flag(u32::from(pps.constrained_intra_pred));
    f.set_transform_skip_enabled_flag(u32::from(pps.transform_skip_enabled));
    f.set_cu_qp_delta_enabled_flag(u32::from(pps.cu_qp_delta_enabled));
    f.set_pps_slice_chroma_qp_offsets_present_flag(u32::from(
        pps.pps_slice_chroma_qp_offsets_present,
    ));
    f.set_weighted_pred_flag(u32::from(pps.weighted_pred));
    f.set_weighted_bipred_flag(u32::from(pps.weighted_bipred));
    f.set_transquant_bypass_enabled_flag(u32::from(pps.transquant_bypass_enabled));
    f.set_tiles_enabled_flag(u32::from(tiles.is_some()));
    f.set_entropy_coding_sync_enabled_flag(u32::from(pps.entropy_coding_sync_enabled));
    f.set_uniform_spacing_flag(u32::from(tiles.is_some_and(|t| t.uniform_spacing)));
    f.set_loop_filter_across_tiles_enabled_flag(u32::from(
        tiles.is_some_and(|t| t.loop_filter_across_tiles_enabled),
    ));
    f.set_pps_loop_filter_across_slices_enabled_flag(u32::from(
        pps.pps_loop_filter_across_slices_enabled,
    ));
    f.set_deblocking_filter_control_present_flag(u32::from(deblocking.is_some()));
    f.set_deblocking_filter_override_enabled_flag(u32::from(
        deblocking.is_some_and(|d| d.deblocking_filter_override_enabled),
    ));
    f.set_pps_deblocking_filter_disabled_flag(u32::from(pps.deblocking_filter_disabled()));
    f.set_pps_scaling_list_data_present_flag(u32::from(pps.scaling_list_data.is_some()));
    f.set_lists_modification_present_flag(u32::from(pps.lists_modification_present));
    f.set_slice_segment_header_extension_present_flag(u32::from(
        pps.slice_segment_header_extension_present,
    ));
    f.set_pps_extension_present_flag(u32::from(pps.range_extension.is_some()));
    f.set_pps_range_extension_flag(u32::from(pps.range_extension.is_some()));
    f
}

/// Fills `out` with each span but the last, less one, as `column_width_minus1` and
/// `row_height_minus1` hold them; the decoder works out the last from the picture's size. Uniform
/// spacing is given as its spans too, which a driver may use or work out again.
fn spans<const N: usize>(spans: &[u32]) -> [u16; N] {
    let mut out = [0; N];
    let given = spans.len().saturating_sub(1);
    for (o, span) in out.iter_mut().zip(spans.iter().take(given)) {
        *o = u16::try_from(span.saturating_sub(1)).unwrap_or(u16::MAX);
    }
    out
}

/// The picture parameter set as the headers take it, under `sps`, its scaling lists' pointer
/// left null. The tiles were checked to fit the headers' arrays (`decode::hevc`).
pub(super) fn std_pps(pps: &Pps, sps: &Sps) -> std_video::StdVideoH265PictureParameterSet {
    let deblocking = pps.deblocking;
    let tiles = pps.tiles.as_ref();
    let widths = tiles.map(|t| t.column_widths(sps)).unwrap_or_default();
    let heights = tiles.map(|t| t.row_heights(sps)).unwrap_or_default();
    std_video::StdVideoH265PictureParameterSet {
        flags: pps_flags(pps),
        pps_pic_parameter_set_id: pps.pps_pic_parameter_set_id,
        pps_seq_parameter_set_id: pps.pps_seq_parameter_set_id,
        sps_video_parameter_set_id: sps.sps_video_parameter_set_id,
        num_extra_slice_header_bits: pps.num_extra_slice_header_bits,
        num_ref_idx_l0_default_active_minus1: pps.num_ref_idx_l0_default_active_minus1,
        num_ref_idx_l1_default_active_minus1: pps.num_ref_idx_l1_default_active_minus1,
        init_qp_minus26: pps.init_qp_minus26,
        diff_cu_qp_delta_depth: pps.diff_cu_qp_delta_depth,
        pps_cb_qp_offset: pps.pps_cb_qp_offset,
        pps_cr_qp_offset: pps.pps_cr_qp_offset,
        pps_beta_offset_div2: deblocking.map_or(0, |d| d.pps_beta_offset_div2),
        pps_tc_offset_div2: deblocking.map_or(0, |d| d.pps_tc_offset_div2),
        log2_parallel_merge_level_minus2: pps.log2_parallel_merge_level_minus2,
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
        num_tile_columns_minus1: tiles.map_or(0, |t| t.num_tile_columns_minus1),
        num_tile_rows_minus1: tiles.map_or(0, |t| t.num_tile_rows_minus1),
        reserved1: 0,
        reserved2: 0,
        column_width_minus1: spans(&widths),
        row_height_minus1: spans(&heights),
        reserved3: 0,
        pScalingLists: ptr::null(),
        pPredictorPaletteEntries: ptr::null(),
    }
}
