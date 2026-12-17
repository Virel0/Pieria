// Translated by hand from the same `dynlink_cuviddec.h`, under the notice in `cuvid.rs`.

//! `CUVIDVP9PICPARAMS`. Its bit fields are plain integers, filled by [`super::pack`] with the
//! widths below, from the lowest bit up.

use std::mem::{align_of, offset_of, size_of};

/// The widths of `frame_bits`' fields, `profile` to `reserved2Bits`: `profile`,
/// `frameContextIdx`, `frameType`, `showFrame`, `errorResilient`, `frameParallelDecoding`,
/// `subSamplingX`, `subSamplingY`, `intraOnly`, `allow_high_precision_mv`,
/// `refreshEntropyProbs`, `reserved2Bits`.
pub(crate) const VP9_FRAME_BITS: [u32; 12] = [3, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2];
/// The widths of `segment_bits`' fields: `segmentEnabled`, `segmentMapUpdate`,
/// `segmentMapTemporalUpdate`, `segmentFeatureMode`, `reserved4Bits`.
pub(crate) const VP9_SEGMENT_BITS: [u32; 5] = [1, 1, 1, 1, 4];

/// `CUVIDVP9PICPARAMS`, in the header's order.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Vp9PicParams {
    pub width: u32,
    pub height: u32,
    pub last_ref_idx: u8,
    pub golden_ref_idx: u8,
    pub alt_ref_idx: u8,
    pub color_space: u8,
    /// `profile` to `reserved2Bits`: [`VP9_FRAME_BITS`].
    pub frame_bits: u16,
    pub reserved16_bits: u16,
    pub ref_frame_sign_bias: [u8; 4],
    pub bit_depth_minus8_luma: u8,
    pub bit_depth_minus8_chroma: u8,
    pub loop_filter_level: u8,
    pub loop_filter_sharpness: u8,
    pub mode_ref_lf_enabled: u8,
    pub log2_tile_columns: u8,
    pub log2_tile_rows: u8,
    /// `segmentEnabled` to `reserved4Bits`: [`VP9_SEGMENT_BITS`].
    pub segment_bits: u8,
    pub segment_feature_enable: [[u8; 4]; 8],
    pub segment_feature_data: [[i16; 4]; 8],
    pub mb_segment_tree_probs: [u8; 7],
    pub segment_pred_probs: [u8; 3],
    pub reserved_segment16_bits: [u8; 2],
    pub qp_y_ac: i32,
    pub qp_y_dc: i32,
    pub qp_ch_dc: i32,
    pub qp_ch_ac: i32,
    pub active_ref_idx: [u32; 3],
    pub reset_frame_context: u32,
    pub mcomp_filter_type: u32,
    pub mb_ref_lf_delta: [u32; 4],
    pub mb_mode_lf_delta: [u32; 2],
    pub frame_tag_size: u32,
    pub offset_to_dct_parts: u32,
    pub reserved128_bits: [u32; 4],
}

// The size and offsets a C compiler gives the structure from the header on x86-64 Linux.
const _: () = {
    assert!(size_of::<Vp9PicParams>() == 220 && align_of::<Vp9PicParams>() == 4);
    assert!(offset_of!(Vp9PicParams, last_ref_idx) == 8);
    assert!(offset_of!(Vp9PicParams, frame_bits) == 12);
    assert!(offset_of!(Vp9PicParams, ref_frame_sign_bias) == 16);
    assert!(offset_of!(Vp9PicParams, loop_filter_level) == 22);
    assert!(offset_of!(Vp9PicParams, segment_bits) == 27);
    assert!(offset_of!(Vp9PicParams, segment_feature_data) == 60);
    assert!(offset_of!(Vp9PicParams, mb_segment_tree_probs) == 124);
    assert!(offset_of!(Vp9PicParams, qp_y_ac) == 136);
    assert!(offset_of!(Vp9PicParams, active_ref_idx) == 152);
    assert!(offset_of!(Vp9PicParams, mb_ref_lf_delta) == 172);
    assert!(offset_of!(Vp9PicParams, frame_tag_size) == 196);
    assert!(offset_of!(Vp9PicParams, offset_to_dct_parts) == 200);
    assert!(offset_of!(Vp9PicParams, reserved128_bits) == 204);
};
