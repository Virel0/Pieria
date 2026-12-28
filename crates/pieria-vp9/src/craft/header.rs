//! Writing an uncompressed header (6.2) for the frame a [`FrameHeader`] describes.

use pieria_headers::vp9::{FrameHeader, RefFrame, SWITCHABLE};

use super::bits::BitWriter;

/// The bits each segment feature's value is coded in, and whether it has a sign (6.2.11).
const FEATURES: [(u32, bool); 4] = [(8, true), (6, true), (2, false), (0, false)];

/// `color_config( )` (6.2.2) for the even profiles.
fn color_config(w: &mut BitWriter, h: &FrameHeader) {
    if h.profile >= 2 {
        w.flag(h.color.bit_depth == 12);
    }
    w.put(u32::from(h.color.color_space), 3);
    w.flag(h.color.color_range);
}

/// `frame_size( )` and `render_size( )` (6.2.3, 6.2.4), the render size the frame's.
fn frame_size(w: &mut BitWriter, h: &FrameHeader) {
    w.put(h.size[0] - 1, 16);
    w.put(h.size[1] - 1, 16);
    w.flag(false);
}

/// The header of a frame that isn't a key frame, up to the interpolation filter.
fn not_key(w: &mut BitWriter, h: &FrameHeader, refs: &[Option<RefFrame>; 8]) {
    if !h.show_frame {
        w.flag(h.intra_only);
    }
    if !h.error_resilient_mode {
        w.put(u32::from(h.reset_frame_context), 2);
    }
    if h.intra_only {
        w.put(0x49_83_42, 24);
        if h.profile > 0 {
            color_config(w, h);
        }
        w.put(u32::from(h.refresh_frame_flags), 8);
        frame_size(w, h);
        return;
    }
    w.put(u32::from(h.refresh_frame_flags), 8);
    for i in 0..3 {
        w.put(u32::from(h.ref_frame_idx[i]), 3);
        w.flag(h.ref_frame_sign_bias[i + 1]);
    }
    // frame_size_with_refs( ): the first reference of the frame's size, if one is.
    let sizes = h
        .ref_frame_idx
        .map(|i| refs[usize::from(i)].map(|r| r.size));
    match sizes.iter().position(|&size| size == Some(h.size)) {
        Some(found) => {
            w.put(1, found as u32 + 1);
        }
        None => {
            w.put(0, 3);
            w.put(h.size[0] - 1, 16);
            w.put(h.size[1] - 1, 16);
        }
    }
    w.flag(false);
    w.flag(h.allow_high_precision_mv);
    w.flag(h.interpolation_filter == SWITCHABLE);
    if h.interpolation_filter != SWITCHABLE {
        w.put([1, 0, 2, 3][usize::from(h.interpolation_filter)], 2);
    }
}

/// `segmentation_params( )` (6.2.11).
fn segmentation(w: &mut BitWriter, h: &FrameHeader) {
    let seg = &h.segmentation;
    w.flag(seg.enabled);
    if !seg.enabled {
        return;
    }
    let prob = |w: &mut BitWriter, p: u8| {
        w.flag(p != 255);
        if p != 255 {
            w.put(u32::from(p), 8);
        }
    };
    w.flag(seg.update_map);
    if seg.update_map {
        seg.tree_probs.iter().for_each(|&p| prob(w, p));
        w.flag(seg.temporal_update);
        if seg.temporal_update {
            seg.pred_probs.iter().for_each(|&p| prob(w, p));
        }
    }
    w.flag(seg.update_data);
    if !seg.update_data {
        return;
    }
    w.flag(seg.abs_or_delta_update);
    for (enabled, data) in seg.feature_enabled.iter().zip(&seg.feature_data) {
        for ((&enabled, &data), (bits, signed)) in enabled.iter().zip(data).zip(FEATURES) {
            w.flag(enabled);
            if enabled {
                w.put(u32::from(data.unsigned_abs()), bits);
                if signed {
                    w.flag(data < 0);
                }
            }
        }
    }
}

/// `tile_info( )` (6.2.13).
fn tile_info(w: &mut BitWriter, h: &FrameHeader) {
    let sb64_cols = h.mi_size()[0].div_ceil(8);
    let mut min_log2 = 0u32;
    while (64 << min_log2) < sb64_cols {
        min_log2 += 1;
    }
    let mut max_log2 = 1u32;
    while (sb64_cols >> max_log2) >= 4 {
        max_log2 += 1;
    }
    let max_log2 = max_log2 - 1;
    let cols = u32::from(h.tile_cols_log2);
    assert!(
        (min_log2..=max_log2).contains(&cols),
        "tile columns the size doesn't allow"
    );
    for _ in min_log2..cols {
        w.flag(true);
    }
    if cols < max_log2 {
        w.flag(false);
    }
    w.flag(h.tile_rows_log2 > 0);
    if h.tile_rows_log2 > 0 {
        w.flag(h.tile_rows_log2 > 1);
    }
}

/// The uncompressed header of the frame `h` describes, before a compressed header of
/// `compressed_size` bytes; `refs` are what the reference slots keep. Loop filter deltas
/// and segmentation features are written as `h` holds them where it says they are updated.
pub(crate) fn write(
    h: &FrameHeader,
    refs: &[Option<RefFrame>; 8],
    compressed_size: usize,
) -> Vec<u8> {
    let w = &mut BitWriter::default();
    w.put(2, 2);
    w.put(u32::from(h.profile & 1), 1);
    w.put(u32::from(h.profile >> 1), 1);
    w.flag(false);
    w.flag(!h.key_frame);
    w.flag(h.show_frame);
    w.flag(h.error_resilient_mode);
    if h.key_frame {
        w.put(0x49_83_42, 24);
        color_config(w, h);
        frame_size(w, h);
    } else {
        not_key(w, h, refs);
    }
    if !h.error_resilient_mode {
        w.flag(h.refresh_frame_context);
        w.flag(h.frame_parallel_decoding_mode);
    }
    w.put(u32::from(h.coded_frame_context_idx), 2);
    let lf = &h.loop_filter;
    w.put(u32::from(lf.level), 6);
    w.put(u32::from(lf.sharpness), 3);
    w.flag(lf.delta_enabled);
    if lf.delta_enabled {
        w.flag(lf.delta_update);
        if lf.delta_update {
            for &delta in lf.ref_deltas.iter().chain(&lf.mode_deltas) {
                w.flag(true);
                w.signed(i32::from(delta), 6);
            }
        }
    }
    let q = &h.quantization;
    w.put(u32::from(q.base_q_idx), 8);
    for delta in [q.delta_q_y_dc, q.delta_q_uv_dc, q.delta_q_uv_ac] {
        w.flag(delta != 0);
        if delta != 0 {
            w.signed(i32::from(delta), 4);
        }
    }
    segmentation(w, h);
    tile_info(w, h);
    w.put(compressed_size as u32, 16);
    std::mem::take(&mut w.bytes)
}

/// A frame that shows the frame of reference slot `slot` (`show_existing_frame`).
pub(crate) fn show_existing(profile: u8, slot: u8) -> Vec<u8> {
    let w = &mut BitWriter::default();
    w.put(2, 2);
    w.put(u32::from(profile & 1), 1);
    w.put(u32::from(profile >> 1), 1);
    w.flag(true);
    w.put(u32::from(slot), 3);
    std::mem::take(&mut w.bytes)
}
