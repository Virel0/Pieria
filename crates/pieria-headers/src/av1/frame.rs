//! AV1 frame headers: the uncompressed header of a frame header OBU or frame OBU in full (AV1
//! specification 5.9 and 6.8), read against the sequence header and the reference slots.

use pieria_bits::BitReader;
use pieria_core::Error;

use super::refs::{NUM_REF_FRAMES, REFS_PER_FRAME, Refs, TOTAL_REFS_PER_FRAME};
use super::sequence::SequenceHeader;
use crate::invalid;

mod filters;
mod grain;
mod motion;
mod size;
mod start;
mod tiles;

pub use filters::{Cdef, LoopFilter, LoopRestoration, Quantization, Segmentation};
pub use grain::FilmGrain;
pub use motion::GlobalMotion;
pub use size::FrameSize;
pub use tiles::TileInfo;

/// `PRIMARY_REF_NONE`: no frame to load state from.
pub const PRIMARY_REF_NONE: u8 = 7;

/// `frame_type`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FrameType {
    /// `KEY_FRAME` (0).
    #[default]
    Key,
    /// `INTER_FRAME` (1).
    Inter,
    /// `INTRA_ONLY_FRAME` (2).
    IntraOnly,
    /// `SWITCH_FRAME` (3).
    Switch,
}

impl FrameType {
    /// The value `frame_type` codes it as.
    pub fn code(self) -> u8 {
        match self {
            FrameType::Key => 0,
            FrameType::Inter => 1,
            FrameType::IntraOnly => 2,
            FrameType::Switch => 3,
        }
    }

    /// `FrameIsIntra`.
    pub fn is_intra(self) -> bool {
        matches!(self, FrameType::Key | FrameType::IntraOnly)
    }
}

/// Every field of a frame's uncompressed header, with the syntax elements' names and the values
/// the semantics derive (`OrderHints`, `RefFrameSignBias`, `SkipModeFrame`…), as Vulkan Video's
/// `StdVideoDecodeAV1PictureInfo` takes them. Arrays indexed by reference frame have
/// `INTRA_FRAME` at 0 and `LAST_FRAME` to `ALTREF_FRAME` at 1 to 7. A header with
/// `show_existing_frame` holds only what that path reads or loads.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FrameHeader {
    /// The OBU's `temporal_id`.
    pub temporal_id: u8,
    /// The OBU's `spatial_id`.
    pub spatial_id: u8,
    /// `show_existing_frame`.
    pub show_existing_frame: bool,
    /// `frame_to_show_map_idx`.
    pub frame_to_show_map_idx: u8,
    /// `frame_presentation_time`, if `temporal_point_info( )` is sent.
    pub frame_presentation_time: Option<u32>,
    /// `display_frame_id`, 0 without frame IDs.
    pub display_frame_id: u32,
    /// `frame_type`, for `show_existing_frame` that of the frame shown.
    pub frame_type: FrameType,
    /// `show_frame`.
    pub show_frame: bool,
    /// `showable_frame`.
    pub showable_frame: bool,
    /// `error_resilient_mode`.
    pub error_resilient_mode: bool,
    /// `disable_cdf_update`.
    pub disable_cdf_update: bool,
    /// `allow_screen_content_tools`.
    pub allow_screen_content_tools: bool,
    /// `force_integer_mv`.
    pub force_integer_mv: bool,
    /// `current_frame_id`, 0 without frame IDs.
    pub current_frame_id: u32,
    /// `frame_size_override_flag`.
    pub frame_size_override_flag: bool,
    /// `order_hint` (`OrderHint`).
    pub order_hint: u8,
    /// `primary_ref_frame`: an index into `ref_frame_idx`, or [`PRIMARY_REF_NONE`].
    pub primary_ref_frame: u8,
    /// `buffer_removal_time_present_flag`.
    pub buffer_removal_time_present: bool,
    /// `buffer_removal_time` by operating point, where sent.
    pub buffer_removal_time: Vec<Option<u32>>,
    /// `refresh_frame_flags`: bit i stores the frame in slot i.
    pub refresh_frame_flags: u8,
    /// `ref_order_hint`, if sent (error resilient mode with order hints).
    pub ref_order_hint: Option<[u8; NUM_REF_FRAMES]>,
    /// `RefValid` after this header's marking: slots whose `ref_order_hint` disagreed, or that
    /// frame IDs place too far back, are no longer valid.
    pub ref_valid: [bool; NUM_REF_FRAMES],
    /// The frame's size, its superres scaling and its render size.
    pub size: FrameSize,
    /// `allow_intrabc`.
    pub allow_intrabc: bool,
    /// `frame_refs_short_signaling`.
    pub frame_refs_short_signaling: bool,
    /// `last_frame_idx`, if `frame_refs_short_signaling`.
    pub last_frame_idx: u8,
    /// `gold_frame_idx`, if `frame_refs_short_signaling`.
    pub gold_frame_idx: u8,
    /// `ref_frame_idx`: the slot of each of `LAST_FRAME` to `ALTREF_FRAME`, sent or set by 7.8.
    pub ref_frame_idx: [u8; REFS_PER_FRAME],
    /// `delta_frame_id_minus_1` for each reference, without frame IDs 0.
    pub delta_frame_id_minus_1: [u32; REFS_PER_FRAME],
    /// `expectedFrameId` for each reference (0 for `LAST_FRAME`), without frame IDs 0.
    pub expected_frame_id: [u32; REFS_PER_FRAME],
    /// `allow_high_precision_mv`.
    pub allow_high_precision_mv: bool,
    /// `is_filter_switchable`.
    pub is_filter_switchable: bool,
    /// `interpolation_filter`: 0 to 3, or 4 (`SWITCHABLE`).
    pub interpolation_filter: u8,
    /// `is_motion_mode_switchable`.
    pub is_motion_mode_switchable: bool,
    /// `use_ref_frame_mvs`.
    pub use_ref_frame_mvs: bool,
    /// `OrderHints`, by reference frame.
    pub order_hints: [u8; TOTAL_REFS_PER_FRAME],
    /// `RefFrameSignBias`, by reference frame.
    pub ref_frame_sign_bias: [bool; TOTAL_REFS_PER_FRAME],
    /// `disable_frame_end_update_cdf`.
    pub disable_frame_end_update_cdf: bool,
    /// `tile_info( )`.
    pub tile_info: TileInfo,
    /// `quantization_params( )`.
    pub quantization: Quantization,
    /// `segmentation_params( )`, with what it keeps from the primary reference frame.
    pub segmentation: Segmentation,
    /// `delta_q_present`.
    pub delta_q_present: bool,
    /// `delta_q_res`.
    pub delta_q_res: u8,
    /// `delta_lf_present`.
    pub delta_lf_present: bool,
    /// `delta_lf_res`.
    pub delta_lf_res: u8,
    /// `delta_lf_multi`.
    pub delta_lf_multi: bool,
    /// `LosslessArray`, by segment.
    pub lossless_array: [bool; 8],
    /// `CodedLossless`.
    pub coded_lossless: bool,
    /// `AllLossless`.
    pub all_lossless: bool,
    /// `loop_filter_params( )`, with the deltas it keeps from the primary reference frame.
    pub loop_filter: LoopFilter,
    /// `cdef_params( )`.
    pub cdef: Cdef,
    /// `lr_params( )`.
    pub loop_restoration: LoopRestoration,
    /// `TxMode`: 0 `ONLY_4X4`, 1 `TX_MODE_LARGEST`, 2 `TX_MODE_SELECT`.
    pub tx_mode: u8,
    /// `reference_select`.
    pub reference_select: bool,
    /// `skip_mode_present`.
    pub skip_mode_present: bool,
    /// `SkipModeFrame`, the two reference frames skip mode uses, if it is allowed.
    pub skip_mode_frame: [u8; 2],
    /// `allow_warped_motion`.
    pub allow_warped_motion: bool,
    /// `reduced_tx_set`.
    pub reduced_tx_set: bool,
    /// `global_motion_params( )`.
    pub global_motion: GlobalMotion,
    /// `film_grain_params( )`, with what `load_grain_params` loaded.
    pub film_grain: FilmGrain,
    /// The length of the uncompressed header in bits, from the start of the OBU payload: a
    /// frame OBU's tile group starts at the next byte.
    pub header_bits: u64,
}

impl FrameHeader {
    /// `FrameIsIntra`.
    pub fn is_intra(&self) -> bool {
        self.frame_type.is_intra()
    }
}

/// What reading a header needs besides its bits.
pub(super) struct Context<'a> {
    pub(super) seq: &'a SequenceHeader,
    pub(super) refs: &'a Refs,
    /// `RefOrderHint`, as this header has it after `ref_order_hint`.
    pub(super) hints: [u8; NUM_REF_FRAMES],
}

impl Context<'_> {
    /// `get_relative_dist( a, b )` (5.9.2).
    pub(super) fn relative_dist(&self, a: u8, b: u8) -> i32 {
        let bits = self.seq.order_hint_bits();
        if bits == 0 {
            return 0;
        }
        let diff = i32::from(a) - i32::from(b);
        let m = 1i32 << (bits - 1);
        (diff & (m - 1)) - (diff & m)
    }
}

/// Reads the uncompressed header at the start of a frame header OBU's or frame OBU's
/// `payload` (5.9), against the sequence header in force and the reference slots, for an OBU
/// of layers `temporal_id` and `spatial_id`. Values outside the ranges 6.8 gives them are
/// refused, and so is a frame larger than the sequence's largest, one that refers to a slot
/// without a valid frame, to one of another size beyond what scaling allows, or one that shows
/// a frame not marked showable.
pub fn parse_frame_header(
    payload: &[u8],
    seq: &SequenceHeader,
    refs: &Refs,
    temporal_id: u8,
    spatial_id: u8,
) -> Result<FrameHeader, Error> {
    let h = parse_any_size(payload, seq, refs, temporal_id, spatial_id)?;
    if !h.show_existing_frame && h.size.passes(seq) {
        return Err(invalid("a frame larger than its sequence's largest"));
    }
    Ok(h)
}

/// As [`parse_frame_header`], but takes a frame larger than the sequence's largest.
pub(super) fn parse_any_size(
    payload: &[u8],
    seq: &SequenceHeader,
    refs: &Refs,
    temporal_id: u8,
    spatial_id: u8,
) -> Result<FrameHeader, Error> {
    let mut r = BitReader::new(payload);
    let mut h = FrameHeader {
        temporal_id,
        spatial_id,
        primary_ref_frame: PRIMARY_REF_NONE,
        ..FrameHeader::default()
    };
    for (valid, slot) in h.ref_valid.iter_mut().zip(&refs.slots) {
        *valid = slot.valid;
    }
    let mut cx = Context {
        seq,
        refs,
        hints: refs.slots.each_ref().map(|s| s.order_hint),
    };
    if seq.reduced_still_picture_header {
        h.show_frame = true;
        h.error_resilient_mode = true;
    } else {
        if r.read_bit()? {
            start::existing(&mut r, &mut h, &cx)?;
            h.header_bits = r.position();
            return Ok(h);
        }
        start::frame_kind(&mut r, &mut h, seq)?;
    }
    if h.frame_type == FrameType::Key && h.show_frame {
        h.ref_valid = [false; NUM_REF_FRAMES];
        cx.hints = [0; NUM_REF_FRAMES];
    }
    start::tools_and_ids(&mut r, &mut h, &cx)?;
    start::order_and_refresh(&mut r, &mut h, &mut cx)?;
    if h.is_intra() {
        size::intra(&mut r, &mut h, &cx)?;
    } else {
        size::inter(&mut r, &mut h, &cx)?;
    }
    h.disable_frame_end_update_cdf =
        seq.reduced_still_picture_header || h.disable_cdf_update || r.read_bit()?;
    if h.primary_ref_frame != PRIMARY_REF_NONE {
        let slot = primary_slot(&h, &cx)?;
        h.loop_filter.loop_filter_ref_deltas = slot.loop_filter_ref_deltas;
        h.loop_filter.loop_filter_mode_deltas = slot.loop_filter_mode_deltas;
        h.segmentation.feature_enabled = slot.feature_enabled;
        h.segmentation.feature_data = slot.feature_data;
    } else {
        h.loop_filter.loop_filter_delta_enabled = true;
        h.loop_filter.loop_filter_ref_deltas = filters::DEFAULT_REF_DELTAS;
    }
    tiles::read(&mut r, &mut h, seq)?;
    filters::quantization(&mut r, &mut h, seq)?;
    filters::segmentation(&mut r, &mut h)?;
    filters::deltas(&mut r, &mut h)?;
    filters::lossless(&mut h)?;
    filters::loop_filter(&mut r, &mut h, seq)?;
    filters::cdef(&mut r, &mut h, seq)?;
    filters::loop_restoration(&mut r, &mut h, seq)?;
    filters::modes(&mut r, &mut h, &cx)?;
    motion::read(&mut r, &mut h, &cx)?;
    grain::read(&mut r, &mut h, &cx)?;
    h.header_bits = r.position();
    Ok(h)
}

/// The slot `primary_ref_frame` names, which must hold a frame.
fn primary_slot<'a>(h: &FrameHeader, cx: &Context<'a>) -> Result<&'a super::refs::RefFrame, Error> {
    let idx = h
        .ref_frame_idx
        .get(usize::from(h.primary_ref_frame))
        .copied()
        .unwrap_or(0);
    let slot = cx.refs.slot(idx);
    if !slot.valid {
        return Err(invalid("a primary reference frame in an empty slot"));
    }
    Ok(slot)
}

#[cfg(test)]
mod tests;
