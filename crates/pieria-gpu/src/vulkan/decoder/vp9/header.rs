//! A VP9 frame's headers as `StdVideoDecodeVP9PictureInfo` and the structures it points to.
//!
//! The driver reads the compressed header and the tiles from the frame's bytes, and keeps the
//! probability contexts, the segmentation map and the previous frame's motion vectors itself;
//! the uncompressed header is given as values. The loop filter deltas and the segmentation
//! features are given as in force for the frame, as `pieria-headers` carries them
//! (`docs/decisions/gpu-vp9-decode.md`).

use std::ptr;

use pieria_headers::vp9::FrameHeader;

use super::ffi::{
    self, COLOR_RANGE, StdColorConfig, StdLoopFilter, StdPictureInfo, StdSegmentation,
    loop_filter_flags, picture_flags, segmentation_flags,
};

/// A frame's `StdVideoDecodeVP9PictureInfo` and what it points to, kept together in a box so
/// the pointers stay valid while it lives.
pub(crate) struct StdPicture {
    pub(crate) info: StdPictureInfo,
    pub(crate) color: StdColorConfig,
    pub(crate) loop_filter: StdLoopFilter,
    pub(crate) segmentation: StdSegmentation,
}

/// The bits of `flags` that are set, packed from bit 0.
pub(super) fn mask(flags: &[bool]) -> u8 {
    flags
        .iter()
        .take(8)
        .enumerate()
        .fold(0, |m, (i, &f)| m | (u8::from(f) << i))
}

/// `flag` where `on`, else nothing.
fn flag(on: bool, flag: u32) -> u32 {
    if on { flag } else { 0 }
}

/// The frame `h` describes, with `UsePrevFrameMvs` as `use_prev_frame_mvs` says (7.2.6).
pub(crate) fn std_picture(h: &FrameHeader, use_prev_frame_mvs: bool) -> Box<StdPicture> {
    let s = &h.segmentation;
    let flags = flag(h.error_resilient_mode, picture_flags::ERROR_RESILIENT_MODE)
        | flag(h.intra_only, picture_flags::INTRA_ONLY)
        | flag(
            h.allow_high_precision_mv,
            picture_flags::ALLOW_HIGH_PRECISION_MV,
        )
        | flag(
            h.refresh_frame_context,
            picture_flags::REFRESH_FRAME_CONTEXT,
        )
        | flag(
            h.frame_parallel_decoding_mode,
            picture_flags::FRAME_PARALLEL_DECODING_MODE,
        )
        | flag(s.enabled, picture_flags::SEGMENTATION_ENABLED)
        | flag(h.show_frame, picture_flags::SHOW_FRAME)
        | flag(use_prev_frame_mvs, picture_flags::USE_PREV_FRAME_MVS);
    let q = &h.quantization;
    let mut p = Box::new(StdPicture {
        info: StdPictureInfo {
            flags,
            profile: u32::from(h.profile),
            frame_type: if h.key_frame {
                ffi::FRAME_TYPE_KEY
            } else {
                ffi::FRAME_TYPE_NON_KEY
            },
            frame_context_idx: h.frame_context_idx,
            reset_frame_context: h.reset_frame_context,
            refresh_frame_flags: h.refresh_frame_flags,
            ref_frame_sign_bias_mask: mask(&h.ref_frame_sign_bias),
            interpolation_filter: u32::from(h.interpolation_filter),
            base_q_idx: q.base_q_idx,
            delta_q_y_dc: q.delta_q_y_dc,
            delta_q_uv_dc: q.delta_q_uv_dc,
            delta_q_uv_ac: q.delta_q_uv_ac,
            tile_cols_log2: h.tile_cols_log2,
            tile_rows_log2: h.tile_rows_log2,
            reserved1: [0; 3],
            p_color_config: ptr::null(),
            p_loop_filter: ptr::null(),
            p_segmentation: ptr::null(),
        },
        color: color(h),
        loop_filter: loop_filter(h),
        segmentation: segmentation(h),
    });
    p.info.p_color_config = &p.color;
    p.info.p_loop_filter = &p.loop_filter;
    p.info.p_segmentation = &p.segmentation;
    p
}

/// The colour configuration the frame is decoded with.
fn color(h: &FrameHeader) -> StdColorConfig {
    let c = &h.color;
    let [x, y] = c.subsampling;
    StdColorConfig {
        flags: flag(c.color_range, COLOR_RANGE),
        bit_depth: c.bit_depth,
        subsampling_x: u8::from(x),
        subsampling_y: u8::from(y),
        reserved1: 0,
        color_space: u32::from(c.color_space),
    }
}

/// The loop filter's parameters. The deltas are those in force for the frame; where the frame
/// updates deltas, every one is marked as updated, to the value in force, which leaves each
/// delta as the frame's own updates would.
fn loop_filter(h: &FrameHeader) -> StdLoopFilter {
    let l = &h.loop_filter;
    let updated = l.delta_enabled && l.delta_update;
    StdLoopFilter {
        flags: flag(l.delta_enabled, loop_filter_flags::DELTA_ENABLED)
            | flag(l.delta_update, loop_filter_flags::DELTA_UPDATE),
        loop_filter_level: l.level,
        loop_filter_sharpness: l.sharpness,
        update_ref_delta: if updated { 0x0F } else { 0 },
        loop_filter_ref_deltas: l.ref_deltas,
        update_mode_delta: if updated { 0x03 } else { 0 },
        loop_filter_mode_deltas: l.mode_deltas,
    }
}

/// The segmentation parameters, the features as in force for the frame.
fn segmentation(h: &FrameHeader) -> StdSegmentation {
    let s = &h.segmentation;
    StdSegmentation {
        flags: flag(s.update_map, segmentation_flags::UPDATE_MAP)
            | flag(s.temporal_update, segmentation_flags::TEMPORAL_UPDATE)
            | flag(s.update_data, segmentation_flags::UPDATE_DATA)
            | flag(
                s.abs_or_delta_update,
                segmentation_flags::ABS_OR_DELTA_UPDATE,
            ),
        segmentation_tree_probs: s.tree_probs,
        segmentation_pred_prob: s.pred_probs,
        feature_enabled: s.feature_enabled.map(|features| mask(&features)),
        feature_data: s.feature_data,
    }
}
