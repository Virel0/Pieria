//! `VAPictureParameterBufferHEVC` from a job's parameter sets and picture.

use pieria_gpu::decode::hevc::Job;
use pieria_headers::hevc::{Pps, SliceType, Sps};

use crate::ffi::hevc::{Picture, PictureParameterBuffer};

/// The picture parameters for `job`, decoded into the surface `target`, with `references` as
/// `ReferenceFrames`.
pub(super) fn parameters(
    job: &Job,
    target: u32,
    references: [Picture; 15],
) -> PictureParameterBuffer {
    let (sps, pps, p) = (&*job.sps, &*job.pps, &job.picture);
    let pcm = sps.pcm;
    let tiles = pps.tiles.as_ref();
    let deblocking = pps.deblocking;
    let widths = tiles.map(|t| t.column_widths(sps)).unwrap_or_default();
    let heights = tiles.map(|t| t.row_heights(sps)).unwrap_or_default();
    let ordering = sps.sub_layer_ordering.last().copied().unwrap_or_default();
    let narrow = |v: u32| u16::try_from(v).unwrap_or(u16::MAX);
    let intra = job
        .slices
        .iter()
        .all(|s| s.header.slice_type == SliceType::I);
    let no_b = job
        .slices
        .iter()
        .all(|s| s.header.slice_type != SliceType::B);
    PictureParameterBuffer {
        curr_pic: Picture {
            picture_id: target,
            pic_order_cnt: p.poc,
            flags: 0,
            va_reserved: [0; 4],
        },
        reference_frames: references,
        pic_width_in_luma_samples: narrow(sps.pic_width_in_luma_samples),
        pic_height_in_luma_samples: narrow(sps.pic_height_in_luma_samples),
        pic_fields: pic_fields(sps, pps, ordering.max_num_reorder_pics == 0, no_b),
        sps_max_dec_pic_buffering_minus1: ordering.max_dec_pic_buffering_minus1,
        bit_depth_luma_minus8: sps.bit_depth_luma_minus8,
        bit_depth_chroma_minus8: sps.bit_depth_chroma_minus8,
        pcm_sample_bit_depth_luma_minus1: pcm.map_or(0, |p| p.pcm_sample_bit_depth_luma_minus1),
        pcm_sample_bit_depth_chroma_minus1: pcm.map_or(0, |p| p.pcm_sample_bit_depth_chroma_minus1),
        log2_min_luma_coding_block_size_minus3: sps.log2_min_luma_coding_block_size_minus3,
        log2_diff_max_min_luma_coding_block_size: sps.log2_diff_max_min_luma_coding_block_size,
        log2_min_transform_block_size_minus2: sps.log2_min_luma_transform_block_size_minus2,
        log2_diff_max_min_transform_block_size: sps.log2_diff_max_min_luma_transform_block_size,
        log2_min_pcm_luma_coding_block_size_minus3: pcm
            .map_or(0, |p| p.log2_min_pcm_luma_coding_block_size_minus3),
        log2_diff_max_min_pcm_luma_coding_block_size: pcm
            .map_or(0, |p| p.log2_diff_max_min_pcm_luma_coding_block_size),
        max_transform_hierarchy_depth_intra: sps.max_transform_hierarchy_depth_intra,
        max_transform_hierarchy_depth_inter: sps.max_transform_hierarchy_depth_inter,
        init_qp_minus26: pps.init_qp_minus26,
        diff_cu_qp_delta_depth: pps.diff_cu_qp_delta_depth,
        pps_cb_qp_offset: pps.pps_cb_qp_offset,
        pps_cr_qp_offset: pps.pps_cr_qp_offset,
        log2_parallel_merge_level_minus2: pps.log2_parallel_merge_level_minus2,
        num_tile_columns_minus1: tiles.map_or(0, |t| t.num_tile_columns_minus1),
        num_tile_rows_minus1: tiles.map_or(0, |t| t.num_tile_rows_minus1),
        column_width_minus1: spans(&widths),
        row_height_minus1: spans(&heights),
        slice_parsing_fields: slice_parsing_fields(sps, pps, p.irap, p.idr, intra),
        log2_max_pic_order_cnt_lsb_minus4: sps.log2_max_pic_order_cnt_lsb_minus4,
        num_short_term_ref_pic_sets: u8::try_from(sps.short_term_ref_pic_sets.len())
            .unwrap_or(u8::MAX),
        num_long_term_ref_pic_sps: u8::try_from(
            sps.long_term_ref_pics.as_ref().map_or(0, Vec::len),
        )
        .unwrap_or(u8::MAX),
        num_ref_idx_l0_default_active_minus1: pps.num_ref_idx_l0_default_active_minus1,
        num_ref_idx_l1_default_active_minus1: pps.num_ref_idx_l1_default_active_minus1,
        pps_beta_offset_div2: deblocking.map_or(0, |d| d.pps_beta_offset_div2),
        pps_tc_offset_div2: deblocking.map_or(0, |d| d.pps_tc_offset_div2),
        num_extra_slice_header_bits: pps.num_extra_slice_header_bits,
        st_rps_bits: u32::from(p.st_rps_bits),
        va_reserved: [0; 8],
    }
}

/// Tile column widths or row heights in coding tree blocks, less one each; every one of them,
/// as VA-API takes them whether the spacing is uniform or not.
fn spans<const N: usize>(spans: &[u32]) -> [u16; N] {
    let mut out = [0; N];
    for (o, span) in out.iter_mut().zip(spans) {
        *o = u16::try_from(span.saturating_sub(1)).unwrap_or(u16::MAX);
    }
    out
}

fn pic_fields(sps: &Sps, pps: &Pps, no_reordering: bool, no_b: bool) -> u32 {
    let bit = |on: bool, at: u32| u32::from(on) << at;
    let tiles = pps.tiles.as_ref();
    u32::from(sps.chroma_format_idc & 3)
        | bit(sps.separate_colour_plane, 2)
        | bit(sps.pcm.is_some(), 3)
        | bit(sps.scaling_list_enabled, 4)
        | bit(pps.transform_skip_enabled, 5)
        | bit(sps.amp_enabled, 6)
        | bit(sps.strong_intra_smoothing_enabled, 7)
        | bit(pps.sign_data_hiding_enabled, 8)
        | bit(pps.constrained_intra_pred, 9)
        | bit(pps.cu_qp_delta_enabled, 10)
        | bit(pps.weighted_pred, 11)
        | bit(pps.weighted_bipred, 12)
        | bit(pps.transquant_bypass_enabled, 13)
        | bit(tiles.is_some(), 14)
        | bit(pps.entropy_coding_sync_enabled, 15)
        | bit(pps.pps_loop_filter_across_slices_enabled, 16)
        | bit(
            tiles.is_some_and(|t| t.loop_filter_across_tiles_enabled),
            17,
        )
        | bit(sps.pcm.is_some_and(|p| p.pcm_loop_filter_disabled), 18)
        | bit(no_reordering, 19)
        | bit(no_b, 20)
}

fn slice_parsing_fields(sps: &Sps, pps: &Pps, irap: bool, idr: bool, intra: bool) -> u32 {
    let bit = |on: bool, at: u32| u32::from(on) << at;
    let deblocking = pps.deblocking;
    bit(pps.lists_modification_present, 0)
        | bit(sps.long_term_ref_pics.is_some(), 1)
        | bit(sps.sps_temporal_mvp_enabled, 2)
        | bit(pps.cabac_init_present, 3)
        | bit(pps.output_flag_present, 4)
        | bit(pps.dependent_slice_segments_enabled, 5)
        | bit(pps.pps_slice_chroma_qp_offsets_present, 6)
        | bit(sps.sample_adaptive_offset_enabled, 7)
        | bit(
            deblocking.is_some_and(|d| d.deblocking_filter_override_enabled),
            8,
        )
        | bit(pps.deblocking_filter_disabled(), 9)
        | bit(pps.slice_segment_header_extension_present, 10)
        | bit(irap, 11)
        | bit(idr, 12)
        | bit(intra, 13)
}
