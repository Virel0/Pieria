//! VP9 frames as a GPU decoder takes them, from the VP9 Bitstream & Decoding Process
//! Specification (v0.7, the WebM project): superframes split into their frames (annex B), each
//! frame's uncompressed header in full (6.2, 7.2), its compressed header read for its syntax
//! (6.3), its tiles' sizes checked (6.4), and what persists from frame to frame: the reference
//! slots' sizes and formats (8.10), the loop filter deltas and the segmentation features (7.2.8,
//! 7.2.10). [`Stream`] keeps that state and places each frame in a slot of a decoded picture
//! buffer.
//!
//! The compressed header's probability updates aren't applied, and no probabilities are kept:
//! the GPU interfaces Pieria hands VP9 to keep the four frame contexts and adapt them
//! themselves, taking the compressed header as bytes (`docs/decisions/gpu-vp9-decode.md`). The
//! header is read through all the same, so a frame whose compressed header doesn't read as the
//! uncompressed one says it should is refused before it reaches a driver.

use pieria_core::Error;

use crate::{Colour, invalid};

mod compressed;
mod config;
mod quant;
mod stream;
mod uncompressed;

pub use config::{VpConfig, parse_vp_config};
pub use quant::{ac_q, dc_q, filter_levels, segment_qindex};
pub use stream::{Decode, Frame, MOST_SLOTS, RefFrame, Stream};

/// The reference slots a decoder keeps (`NUM_REF_FRAMES`).
pub const NUM_REF_FRAMES: usize = 8;
/// The references an inter frame names: `LAST_FRAME`, `GOLDEN_FRAME`, `ALTREF_FRAME`.
pub const REFS_PER_FRAME: usize = 3;
/// The segments of a segmentation map (`MAX_SEGMENTS`).
pub const MAX_SEGMENTS: usize = 8;
/// The features each segment may set (`SEG_LVL_MAX`).
pub const SEG_LVL_MAX: usize = 4;
/// The quantizer feature (`SEG_LVL_ALT_Q`).
pub const SEG_LVL_ALT_Q: usize = 0;
/// The loop filter feature (`SEG_LVL_ALT_L`).
pub const SEG_LVL_ALT_L: usize = 1;
/// The reference frame feature (`SEG_LVL_REF_FRAME`).
pub const SEG_LVL_REF_FRAME: usize = 2;
/// The skip feature (`SEG_LVL_SKIP`).
pub const SEG_LVL_SKIP: usize = 3;
/// `interpolation_filter` when each block chooses its own (`SWITCHABLE`).
pub const SWITCHABLE: u8 = 4;
/// `color_space` of sRGB (`CS_RGB`).
pub const CS_RGB: u8 = 7;

/// A frame's colour configuration (6.2.2), as coded in a key frame or intra-only frame, or
/// carried over from the last one for an inter frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColorConfig {
    /// `BitDepth`: 8, 10 or 12.
    pub bit_depth: u8,
    /// `color_space` (7.2.2): 0 unknown to 7 sRGB.
    pub color_space: u8,
    /// `color_range`: whether samples use the full range.
    pub color_range: bool,
    /// `subsampling_x` and `subsampling_y`: both set for 4:2:0.
    pub subsampling: [bool; 2],
}

/// H.273's code for what is unspecified.
const UNSPECIFIED: u8 = 2;

/// H.273's matrix codes for BT.2020's non-constant and constant luminance.
const BT2020_NCL: u8 = 9;
const BT2020_CL: u8 = 10;

impl ColorConfig {
    /// The colour of frames of this configuration in ITU-T H.273's code points (7.2.2):
    /// `color_range` as the range and `color_space` as the matrix (CS_BT_601 and CS_SMPTE_170
    /// 6, CS_BT_709 1, CS_SMPTE_240 7, CS_BT_2020 9, CS_RGB 0). VP9 carries no primaries or
    /// transfer, so those come from `outside`, the primaries, transfer and matrix a container
    /// describes, else are unspecified; so does the matrix where `color_space` is CS_UNKNOWN
    /// (signalled outside the bitstream) or reserved, and whether BT.2020's luminance is
    /// constant, which 7.2.2's note leaves to the container and is otherwise non-constant.
    pub fn colour(&self, outside: Option<[u8; 3]>) -> Colour {
        let [primaries, transfer, container] = outside.unwrap_or([UNSPECIFIED; 3]);
        let matrix = match self.color_space {
            // CS_BT_601, and CS_SMPTE_170, whose matrix is BT.601's.
            1 | 3 => 6,
            2 => 1,
            4 => 7,
            5 if container == BT2020_CL => BT2020_CL,
            5 => BT2020_NCL,
            CS_RGB => 0,
            _ => container,
        };
        Colour {
            primaries,
            transfer,
            matrix,
            full_range: self.color_range,
        }
    }
}

/// The loop filter's parameters in force for a frame (6.2.8): the deltas as the frame leaves
/// them, those it doesn't code carried over from earlier frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoopFilter {
    /// `loop_filter_level`.
    pub level: u8,
    /// `loop_filter_sharpness`.
    pub sharpness: u8,
    /// `loop_filter_delta_enabled`.
    pub delta_enabled: bool,
    /// `loop_filter_delta_update`.
    pub delta_update: bool,
    /// `loop_filter_ref_deltas`, by `INTRA_FRAME` to `ALTREF_FRAME`.
    pub ref_deltas: [i8; 4],
    /// `loop_filter_mode_deltas`.
    pub mode_deltas: [i8; 2],
}

/// The quantizer parameters (6.2.9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Quantization {
    /// `base_q_idx`.
    pub base_q_idx: u8,
    /// `delta_q_y_dc`.
    pub delta_q_y_dc: i8,
    /// `delta_q_uv_dc`.
    pub delta_q_uv_dc: i8,
    /// `delta_q_uv_ac`.
    pub delta_q_uv_ac: i8,
}

impl Quantization {
    /// `Lossless`: the base index and all three deltas 0.
    pub fn lossless(&self) -> bool {
        *self == Self::default()
    }
}

/// The segmentation parameters in force for a frame (6.2.11): the features as the frame
/// leaves them, carried over from earlier frames where it doesn't update them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Segmentation {
    /// `segmentation_enabled`.
    pub enabled: bool,
    /// `segmentation_update_map`.
    pub update_map: bool,
    /// `segmentation_tree_probs`: 255 each where the map isn't updated.
    pub tree_probs: [u8; 7],
    /// `segmentation_temporal_update`.
    pub temporal_update: bool,
    /// `segmentation_pred_prob`: 255 each without a temporal update.
    pub pred_probs: [u8; 3],
    /// `segmentation_update_data`.
    pub update_data: bool,
    /// `segmentation_abs_or_delta_update`.
    pub abs_or_delta_update: bool,
    /// `FeatureEnabled`, by segment and feature.
    pub feature_enabled: [[bool; SEG_LVL_MAX]; MAX_SEGMENTS],
    /// `FeatureData`, by segment and feature.
    pub feature_data: [[i16; SEG_LVL_MAX]; MAX_SEGMENTS],
}

/// What a frame's headers say (6.2, and of 6.3 the transform and reference modes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameHeader {
    /// `Profile`, 0 to 3.
    pub profile: u8,
    /// Whether `frame_type` is `KEY_FRAME`.
    pub key_frame: bool,
    /// `show_frame`.
    pub show_frame: bool,
    /// `error_resilient_mode`.
    pub error_resilient_mode: bool,
    /// `intra_only` (clear for a key frame).
    pub intra_only: bool,
    /// `reset_frame_context`.
    pub reset_frame_context: u8,
    /// The colour configuration the frame is decoded with.
    pub color: ColorConfig,
    /// `refresh_frame_flags`: bit i stores the frame in reference slot i.
    pub refresh_frame_flags: u8,
    /// `ref_frame_idx`, the reference slots of `LAST_FRAME` to `ALTREF_FRAME`; 0 for an intra
    /// frame.
    pub ref_frame_idx: [u8; REFS_PER_FRAME],
    /// `ref_frame_sign_bias`, by `INTRA_FRAME` to `ALTREF_FRAME`, as in force once the header
    /// is read: all clear where `setup_past_independence` ran.
    pub ref_frame_sign_bias: [bool; 4],
    /// `FrameWidth` and `FrameHeight`.
    pub size: [u32; 2],
    /// The render size, `renderWidth` and `renderHeight`.
    pub render_size: [u32; 2],
    /// `allow_high_precision_mv`.
    pub allow_high_precision_mv: bool,
    /// `interpolation_filter`: 0 `EIGHTTAP` to 3 `BILINEAR`, or [`SWITCHABLE`]; 0 for an intra
    /// frame.
    pub interpolation_filter: u8,
    /// `refresh_frame_context`.
    pub refresh_frame_context: bool,
    /// `frame_parallel_decoding_mode`.
    pub frame_parallel_decoding_mode: bool,
    /// `frame_context_idx` once the uncompressed header is read: the context the frame is
    /// decoded with and saved to, 0 for an intra or error resilient frame (6.2).
    pub frame_context_idx: u8,
    /// `frame_context_idx` as coded, before an intra or error resilient frame sets it to 0: the
    /// context `reset_frame_context` 2 resets.
    pub coded_frame_context_idx: u8,
    /// The loop filter's parameters.
    pub loop_filter: LoopFilter,
    /// The quantizer's.
    pub quantization: Quantization,
    /// The segmentation's.
    pub segmentation: Segmentation,
    /// `tile_cols_log2`.
    pub tile_cols_log2: u8,
    /// `tile_rows_log2`.
    pub tile_rows_log2: u8,
    /// The uncompressed header's length in bytes, its trailing bits included: where the
    /// compressed header starts.
    pub uncompressed_size: u32,
    /// `header_size_in_bytes`, the compressed header's length.
    pub compressed_size: u16,
    /// `tx_mode`, 0 `ONLY_4X4` to 4 `TX_MODE_SELECT`.
    pub tx_mode: u8,
    /// `reference_mode`: 0 single, 1 compound, 2 chosen per block; 0 for an intra frame.
    pub reference_mode: u8,
}

impl FrameHeader {
    /// `FrameIsIntra`: a key frame or an intra-only frame.
    pub fn intra(&self) -> bool {
        self.key_frame || self.intra_only
    }

    /// `MiCols` and `MiRows`, the frame's size in 8x8 blocks.
    pub fn mi_size(&self) -> [u32; 2] {
        self.size.map(|s| s.div_ceil(8))
    }
}

/// The frames of a chunk as a container stores it: those its superframe index lists (annex B),
/// or the chunk alone where it ends in no index. An index whose frames don't fit before it, or
/// that lists an empty frame, is refused.
pub fn frames(chunk: &[u8]) -> Result<Vec<&[u8]>, Error> {
    let Some(&last) = chunk.last() else {
        return Err(invalid("an empty VP9 chunk"));
    };
    if last & 0xE0 != 0xC0 {
        return Ok(vec![chunk]);
    }
    let bytes = usize::from((last >> 3) & 3) + 1;
    let count = usize::from(last & 7) + 1;
    let index = 2 + bytes * count;
    let Some(at) = chunk.len().checked_sub(index) else {
        return Ok(vec![chunk]);
    };
    if chunk.get(at) != Some(&last) {
        return Ok(vec![chunk]);
    }
    let sizes = chunk.get(at + 1..chunk.len() - 1).unwrap_or_default();
    let mut frames = Vec::with_capacity(count);
    let mut start = 0usize;
    for size in sizes.chunks_exact(bytes) {
        // Each size is little endian, as libvpx writes it (docs/observations/vp9-superframes.md).
        let size = size
            .iter()
            .rev()
            .fold(0usize, |v, &b| (v << 8) | usize::from(b));
        let end = start
            .checked_add(size)
            .filter(|&e| size > 0 && e <= at)
            .ok_or(invalid("a VP9 superframe index whose frames don't fit"))?;
        frames.push(chunk.get(start..end).unwrap_or_default());
        start = end;
    }
    Ok(frames)
}

#[cfg(test)]
mod tests;
