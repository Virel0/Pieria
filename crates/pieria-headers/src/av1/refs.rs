//! The eight reference frame slots and what each keeps of the frame stored in it (AV1
//! specification 7.20 and 7.21).

use super::frame::{FilmGrain, FrameHeader, FrameType};
use super::sequence::SequenceHeader;

/// `NUM_REF_FRAMES`: the slots frames are stored in.
pub const NUM_REF_FRAMES: usize = 8;
/// `REFS_PER_FRAME`: the references an inter frame names, `LAST_FRAME` to `ALTREF_FRAME`.
pub const REFS_PER_FRAME: usize = 7;
/// `TOTAL_REFS_PER_FRAME`: arrays indexed by reference frame, `INTRA_FRAME` (0) included.
pub const TOTAL_REFS_PER_FRAME: usize = 8;

/// What a reference slot keeps of the frame stored in it (7.20), with the names 7.20 gives the
/// arrays (`RefFrameId[ i ]` is `frame_id`, and so on), and what Vulkan Video's
/// `StdVideoDecodeAV1ReferenceInfo` takes besides.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RefFrame {
    /// `RefValid`: the slot holds a frame that may be referred to.
    pub valid: bool,
    /// `RefFrameId`.
    pub frame_id: u32,
    /// `RefUpscaledWidth`.
    pub upscaled_width: u32,
    /// `RefFrameWidth`.
    pub frame_width: u32,
    /// `RefFrameHeight`.
    pub frame_height: u32,
    /// `RefRenderWidth`.
    pub render_width: u32,
    /// `RefRenderHeight`.
    pub render_height: u32,
    /// `RefMiCols`.
    pub mi_cols: u32,
    /// `RefMiRows`.
    pub mi_rows: u32,
    /// `RefFrameType`.
    pub frame_type: FrameType,
    /// `RefSubsamplingX`.
    pub subsampling_x: bool,
    /// `RefSubsamplingY`.
    pub subsampling_y: bool,
    /// `RefBitDepth`.
    pub bit_depth: u8,
    /// `RefOrderHint`.
    pub order_hint: u8,
    /// `SavedOrderHints`, by reference frame (`LAST_FRAME` is 1).
    pub saved_order_hints: [u8; TOTAL_REFS_PER_FRAME],
    /// `SavedGmParams`, by reference frame.
    pub gm_params: [[i32; 6]; TOTAL_REFS_PER_FRAME],
    /// The saved `loop_filter_ref_deltas`.
    pub loop_filter_ref_deltas: [i8; TOTAL_REFS_PER_FRAME],
    /// The saved `loop_filter_mode_deltas`.
    pub loop_filter_mode_deltas: [i8; 2],
    /// The saved `FeatureEnabled`, by segment and feature.
    pub feature_enabled: [[bool; 8]; 8],
    /// The saved `FeatureData`, by segment and feature.
    pub feature_data: [[i16; 8]; 8],
    /// The saved film grain parameters (all zero when the sequence has none).
    pub film_grain: FilmGrain,
    /// The frame's `showable_frame`: whether `show_existing_frame` may still show it. Cleared
    /// once a key frame has been shown that way, which may happen only once.
    pub showable_frame: bool,
    /// The frame's `RefFrameSignBias`, by reference frame.
    pub ref_frame_sign_bias: [bool; TOTAL_REFS_PER_FRAME],
    /// The frame's `disable_frame_end_update_cdf`.
    pub disable_frame_end_update_cdf: bool,
    /// The frame's `segmentation_enabled`.
    pub segmentation_enabled: bool,
}

/// The decoder's reference state: the eight slots, and the last frame ID read (`PrevFrameID`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Refs {
    /// The slots, `RefValid` false in each until a frame is stored.
    pub slots: [RefFrame; NUM_REF_FRAMES],
    /// `current_frame_id` of the last frame header with one, if any.
    pub prev_frame_id: Option<u32>,
}

impl Refs {
    /// The slot `idx`, an index below [`NUM_REF_FRAMES`] (a 3-bit field).
    pub fn slot(&self, idx: u8) -> &RefFrame {
        let i = usize::from(idx) % NUM_REF_FRAMES;
        self.slots.get(i).unwrap_or(&EMPTY)
    }

    /// Stores the frame `h` describes in the slots its `refresh_frame_flags` names (7.20), after
    /// the marking its header did: the slots its `ref_order_hint` or frame ID made invalid. For
    /// `show_existing_frame` of a key frame, the frame shown is loaded first (7.21) and stored in
    /// every slot.
    pub fn update(&mut self, h: &FrameHeader, seq: &SequenceHeader) {
        if h.show_existing_frame {
            let mut shown = self.slot(h.frame_to_show_map_idx).clone();
            if h.frame_type == FrameType::Key {
                shown.showable_frame = false;
                shown.film_grain = h.film_grain.clone();
                for slot in &mut self.slots {
                    *slot = shown.clone();
                }
                self.prev_frame_id = seq.frame_id_numbers_present.then_some(shown.frame_id);
            }
            return;
        }
        let stored = stored(h, seq);
        for (i, slot) in self.slots.iter_mut().enumerate() {
            if (h.refresh_frame_flags >> i) & 1 == 1 {
                *slot = stored.clone();
            } else {
                slot.valid = h.ref_valid.get(i).copied().unwrap_or(false);
                if let Some(hint) = h.ref_order_hint.and_then(|hints| hints.get(i).copied()) {
                    slot.order_hint = hint;
                }
            }
        }
        if seq.frame_id_numbers_present {
            self.prev_frame_id = Some(h.current_frame_id);
        }
    }
}

/// An empty slot, for indexes that can't happen.
static EMPTY: RefFrame = RefFrame {
    valid: false,
    frame_id: 0,
    upscaled_width: 0,
    frame_width: 0,
    frame_height: 0,
    render_width: 0,
    render_height: 0,
    mi_cols: 0,
    mi_rows: 0,
    frame_type: FrameType::Key,
    subsampling_x: false,
    subsampling_y: false,
    bit_depth: 0,
    order_hint: 0,
    saved_order_hints: [0; TOTAL_REFS_PER_FRAME],
    gm_params: [[0; 6]; TOTAL_REFS_PER_FRAME],
    loop_filter_ref_deltas: [0; TOTAL_REFS_PER_FRAME],
    loop_filter_mode_deltas: [0; 2],
    feature_enabled: [[false; 8]; 8],
    feature_data: [[0; 8]; 8],
    film_grain: FilmGrain::NONE,
    showable_frame: false,
    ref_frame_sign_bias: [false; TOTAL_REFS_PER_FRAME],
    disable_frame_end_update_cdf: false,
    segmentation_enabled: false,
};

/// What a slot keeps of the decoded frame `h` describes.
fn stored(h: &FrameHeader, seq: &SequenceHeader) -> RefFrame {
    let c = &seq.color_config;
    let s = &h.size;
    RefFrame {
        valid: true,
        frame_id: h.current_frame_id,
        upscaled_width: s.upscaled_width,
        frame_width: s.frame_width,
        frame_height: s.frame_height,
        render_width: s.render_width,
        render_height: s.render_height,
        mi_cols: s.mi_cols,
        mi_rows: s.mi_rows,
        frame_type: h.frame_type,
        subsampling_x: c.subsampling_x,
        subsampling_y: c.subsampling_y,
        bit_depth: c.bit_depth(),
        order_hint: h.order_hint,
        saved_order_hints: h.order_hints,
        gm_params: h.global_motion.gm_params,
        loop_filter_ref_deltas: h.loop_filter.loop_filter_ref_deltas,
        loop_filter_mode_deltas: h.loop_filter.loop_filter_mode_deltas,
        feature_enabled: h.segmentation.feature_enabled,
        feature_data: h.segmentation.feature_data,
        film_grain: h.film_grain.clone(),
        showable_frame: h.showable_frame,
        ref_frame_sign_bias: h.ref_frame_sign_bias,
        disable_frame_end_update_cdf: h.disable_frame_end_update_cdf,
        segmentation_enabled: h.segmentation.segmentation_enabled,
    }
}

#[cfg(test)]
mod tests;
