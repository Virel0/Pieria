// The declarations in this file are translated by hand from NVIDIA's `dynlink_cuviddec.h`, NVDEC
// API 12.1, as published in nv-codec-headers at tag n12.1.14.1 (commit 7c8e7fc751f8), the same
// release as the NVENC declarations. Only what Pieria uses is translated: structure fields it
// never sets are kept as opaque runs of the same size and alignment, and must stay zero. The
// header's notice:
//
// Copyright (c) 2010-2023 NVIDIA Corporation
//
// Permission is hereby granted, free of charge, to any person
// obtaining a copy of this software and associated documentation
// files (the "Software"), to deal in the Software without
// restriction, including without limitation the rights to use,
// copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the software, and to permit persons to whom the
// software is furnished to do so, subject to the following
// conditions:
//
// The above copyright notice and this permission notice shall be
// included in all copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
// EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES
// OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
// NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT
// HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY,
// WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
// FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR
// OTHER DEALINGS IN THE SOFTWARE.

//! NVDEC's decoding interface as `#[repr(C)]` Rust, for 64-bit Linux, where the header's
//! `tcu_ulong` is 64 bits. Sizes and field offsets are checked at build time against the values
//! the header gives on x86-64 Linux. C's bit fields are plain integers here, each filled by
//! [`pack`] with the header's fields from the lowest bit up, as x86-64's C compilers lay them
//! out (the tests check each field's place against that).

use std::ffi::c_void;
use std::mem::{align_of, offset_of, size_of};

mod h264;
mod hevc;
mod mpeg2;
mod vp9;

pub(crate) use h264::{H264_DPB, H264DpbEntry, H264PicParams};
pub(crate) use hevc::{HEVC_CURRENT, HEVC_REFERENCES, HEVC_TILES, HevcPicParams};
pub(crate) use mpeg2::Mpeg2PicParams;
pub(crate) use vp9::{VP9_FRAME_BITS, VP9_SEGMENT_BITS, Vp9PicParams};

// cudaVideoCodec.
pub(crate) const CODEC_MPEG2: u32 = 1;
pub(crate) const CODEC_VC1: u32 = 3;
pub(crate) const CODEC_H264: u32 = 4;
pub(crate) const CODEC_HEVC: u32 = 8;
pub(crate) const CODEC_VP9: u32 = 10;
pub(crate) const CODEC_AV1: u32 = 11;
// cudaVideoChromaFormat.
pub(crate) const CHROMA_420: u32 = 1;
// cudaVideoSurfaceFormat.
pub(crate) const SURFACE_NV12: u32 = 0;
pub(crate) const SURFACE_P016: u32 = 1;
// cudaVideoCreateFlags, cudaVideoDeinterlaceMode.
pub(crate) const CREATE_PREFER_CUVID: u64 = 0x04;
pub(crate) const DEINTERLACE_WEAVE: u32 = 0;
// cuvidDecodeStatus.
pub(crate) const STATUS_IN_PROGRESS: u32 = 1;
pub(crate) const STATUS_SUCCESS: u32 = 2;

pub(crate) type GetDecoderCaps = unsafe extern "C" fn(*mut DecodeCaps) -> u32;
pub(crate) type CreateDecoder =
    unsafe extern "C" fn(*mut *mut c_void, *mut DecodeCreateInfo) -> u32;
pub(crate) type DestroyDecoder = unsafe extern "C" fn(*mut c_void) -> u32;
pub(crate) type DecodePicture = unsafe extern "C" fn(*mut c_void, *mut PicParams) -> u32;
pub(crate) type GetDecodeStatus = unsafe extern "C" fn(*mut c_void, i32, *mut DecodeStatus) -> u32;
pub(crate) type MapVideoFrame =
    unsafe extern "C" fn(*mut c_void, i32, *mut u64, *mut u32, *mut ProcParams) -> u32;
pub(crate) type UnmapVideoFrame = unsafe extern "C" fn(*mut c_void, u64) -> u32;
/// `CUVIDDECODECAPS`.
#[repr(C)]
pub(crate) struct DecodeCaps {
    pub codec_type: u32,
    pub chroma_format: u32,
    pub bit_depth_minus8: u32,
    pub reserved1: [u32; 3],
    pub is_supported: u8,
    pub num_nvdecs: u8,
    pub output_format_mask: u16,
    pub max_width: u32,
    pub max_height: u32,
    pub max_mb_count: u32,
    pub min_width: u16,
    pub min_height: u16,
    pub histogram: [u8; 4],
    pub reserved3: [u32; 10],
}

/// The `display_area` and `target_rect` of `CUVIDDECODECREATEINFO`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct Rect {
    pub left: i16,
    pub top: i16,
    pub right: i16,
    pub bottom: i16,
}

/// `CUVIDDECODECREATEINFO`.
#[repr(C)]
pub(crate) struct DecodeCreateInfo {
    pub width: u64,
    pub height: u64,
    pub num_decode_surfaces: u64,
    pub codec_type: u32,
    pub chroma_format: u32,
    pub creation_flags: u64,
    pub bit_depth_minus8: u64,
    pub intra_decode_only: u64,
    pub max_width: u64,
    pub max_height: u64,
    pub reserved1: u64,
    pub display_area: Rect,
    pub output_format: u32,
    pub deinterlace_mode: u32,
    pub target_width: u64,
    pub target_height: u64,
    pub num_output_surfaces: u64,
    pub vid_lock: *mut c_void,
    pub target_rect: Rect,
    pub enable_histogram: u64,
    pub reserved2: [u64; 4],
}

/// One of the `ref_frame` entries of `CUVIDAV1PICPARAMS`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Av1RefFrame {
    pub width: u32,
    pub height: u32,
    pub index: u8,
    pub reserved: [u8; 3],
}

/// One of the `global_motion` entries of `CUVIDAV1PICPARAMS`: `invalid` in bit 0 of `bits`,
/// `wmtype` in bits 1 and 2.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Av1GlobalMotion {
    pub bits: u8,
    pub reserved: [u8; 3],
    pub wmmat: [i32; 6],
}

/// `CUVIDAV1PICPARAMS`. Its bit fields are the `*_bits` integers; film grain, which Pieria
/// never asks the driver to add, is the opaque `film_grain` run, zero.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Av1PicParams {
    pub width: u32,
    pub height: u32,
    pub frame_offset: u32,
    pub decode_pic_idx: i32,
    /// `profile` to `enable_fgs`.
    pub sequence_bits: u32,
    /// `frame_type` to `skip_mode`.
    pub frame_bits: u32,
    /// `num_tile_cols`, `num_tile_rows`, `context_update_tile_id`.
    pub tiling_bits: u32,
    pub tile_widths: [u16; 64],
    pub tile_heights: [u16; 64],
    /// `cdef_damping_minus_3`, `cdef_bits`.
    pub cdef_bits: u8,
    pub cdef_y_strength: [u8; 8],
    pub cdef_uv_strength: [u8; 8],
    /// `SkipModeFrame0` in the low four bits, `SkipModeFrame1` in the high four.
    pub skip_mode_frames: u8,
    pub base_qindex: u8,
    pub qp_y_dc_delta_q: i8,
    pub qp_u_dc_delta_q: i8,
    pub qp_v_dc_delta_q: i8,
    pub qp_u_ac_delta_q: i8,
    pub qp_v_ac_delta_q: i8,
    pub qm_y: u8,
    pub qm_u: u8,
    pub qm_v: u8,
    /// `segmentation_enabled` to `segmentation_temporal_update`.
    pub segmentation_bits: u8,
    pub segmentation_feature_data: [[i16; 8]; 8],
    pub segmentation_feature_mask: [u8; 8],
    pub loop_filter_level: [u8; 2],
    pub loop_filter_level_u: u8,
    pub loop_filter_level_v: u8,
    pub loop_filter_sharpness: u8,
    pub loop_filter_ref_deltas: [i8; 8],
    pub loop_filter_mode_deltas: [i8; 2],
    /// `loop_filter_delta_enabled` to `delta_lf_multi`.
    pub loop_filter_bits: u8,
    pub lr_unit_size: [u8; 3],
    pub lr_type: [u8; 3],
    pub primary_ref_frame: u8,
    pub ref_frame_map: [u8; 8],
    /// `temporal_layer_id`, `spatial_layer_id`.
    pub layer_bits: u8,
    pub reserved5: [u8; 4],
    pub ref_frame: [Av1RefFrame; 7],
    pub global_motion: [Av1GlobalMotion; 7],
    pub film_grain: [u16; 116],
    pub reserved: [i32; 7],
}

/// `CUVIDVC1PICPARAMS`: every field an `int`, in the header's order.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Vc1PicParams {
    pub forward_ref_idx: i32,
    pub backward_ref_idx: i32,
    pub frame_width: i32,
    pub frame_height: i32,
    pub intra_pic_flag: i32,
    pub ref_pic_flag: i32,
    pub progressive_fcm: i32,
    pub profile: i32,
    pub postprocflag: i32,
    pub pulldown: i32,
    pub interlace: i32,
    pub tfcntrflag: i32,
    pub finterpflag: i32,
    pub psf: i32,
    pub multires: i32,
    pub syncmarker: i32,
    pub rangered: i32,
    pub maxbframes: i32,
    pub panscan_flag: i32,
    pub refdist_flag: i32,
    pub extended_mv: i32,
    pub dquant: i32,
    pub vstransform: i32,
    pub loopfilter: i32,
    pub fastuvmc: i32,
    pub overlap: i32,
    pub quantizer: i32,
    pub extended_dmv: i32,
    pub range_mapy_flag: i32,
    pub range_mapy: i32,
    pub range_mapuv_flag: i32,
    pub range_mapuv: i32,
    pub rangeredfrm: i32,
}

/// `CUVIDPICPARAMS`'s codec-specific union, with the members Pieria uses translated.
#[repr(C, align(8))]
#[derive(Clone, Copy)]
pub(crate) union CodecSpecific {
    pub av1: Av1PicParams,
    pub vc1: Vc1PicParams,
    pub vp9: Vp9PicParams,
    pub h264: H264PicParams,
    pub hevc: HevcPicParams,
    pub mpeg2: Mpeg2PicParams,
    pub reserved: [u32; 1024],
}

/// `CUVIDPICPARAMS`.
#[repr(C)]
pub(crate) struct PicParams {
    pub pic_width_in_mbs: i32,
    pub frame_height_in_mbs: i32,
    pub curr_pic_idx: i32,
    pub field_pic_flag: i32,
    pub bottom_field_flag: i32,
    pub second_field: i32,
    pub bitstream_data_len: u32,
    pub bitstream_data: *const u8,
    pub num_slices: u32,
    pub slice_data_offsets: *const u32,
    pub ref_pic_flag: i32,
    pub intra_pic_flag: i32,
    pub reserved: [u32; 30],
    pub codec_specific: CodecSpecific,
}

/// `CUVIDPROCPARAMS`: the four fields Pieria sets, then the rest, zero (no raw input, the
/// default CUDA stream, no histogram).
#[repr(C)]
pub(crate) struct ProcParams {
    pub progressive_frame: i32,
    pub second_field: i32,
    pub top_field_first: i32,
    pub unpaired_field: i32,
    pub rest: [u64; 31],
}

/// `CUVIDGETDECODESTATUS`.
#[repr(C)]
pub(crate) struct DecodeStatus {
    pub decode_status: u32,
    pub reserved: [u32; 31],
    pub p_reserved: [u64; 8],
}

/// The widths of `sequence_bits`' fields, `profile` to `enable_fgs`, lowest first.
pub(crate) const SEQUENCE_BITS: [u32; 18] = [3, 1, 1, 1, 1, 4, 1, 1, 1, 1, 1, 1, 3, 1, 1, 1, 1, 1];
/// The widths of `frame_bits`' fields, `frame_type` to `skip_mode`.
pub(crate) const FRAME_BITS: [u32; 22] = [
    2, 1, 1, 1, 1, 3, 1, 1, 3, 1, 1, 1, 1, 2, 1, 1, 1, 2, 1, 1, 1, 1,
];
/// `tiling_bits`: `num_tile_cols`, `num_tile_rows`, `context_update_tile_id`.
pub(crate) const TILING_BITS: [u32; 3] = [8, 8, 16];
/// `cdef_bits`: `cdef_damping_minus_3`, `cdef_bits`.
pub(crate) const CDEF_BITS: [u32; 2] = [2, 2];
/// `skip_mode_frames`, and `layer_bits`: two fields of four bits.
pub(crate) const NIBBLES: [u32; 2] = [4, 4];
/// `segmentation_bits`: `segmentation_enabled`, `_update_map`, `_update_data`,
/// `_temporal_update`.
pub(crate) const SEGMENTATION_BITS: [u32; 4] = [1, 1, 1, 1];
/// `loop_filter_bits`: `loop_filter_delta_enabled`, `loop_filter_delta_update`,
/// `delta_lf_present`, `delta_lf_res`, `delta_lf_multi`.
pub(crate) const LOOP_FILTER_BITS: [u32; 5] = [1, 1, 1, 2, 1];
/// A `global_motion` entry's `bits`: `invalid`, `wmtype`.
pub(crate) const GLOBAL_MOTION_BITS: [u32; 2] = [1, 2];

/// Packs bit fields into an integer, the first in the lowest bits, as x86-64's C compilers lay
/// out a run of bit fields: each value at its width in turn, a value too wide for its field cut
/// to it.
pub(crate) fn pack(values: &[u32], widths: &[u32]) -> u32 {
    let (word, _) =
        values
            .iter()
            .zip(widths)
            .fold((0_u64, 0_u32), |(word, at), (&value, &width)| {
                let mask = (1_u64 << width) - 1;
                (word | ((u64::from(value) & mask) << at), at + width)
            });
    word as u32
}

/// [`pack`] for a field of one byte.
pub(crate) fn pack_byte(values: &[u32], widths: &[u32]) -> u8 {
    pack(values, widths) as u8
}

impl Av1PicParams {
    /// Every field zero.
    pub(crate) const ZERO: Self = Self {
        width: 0,
        height: 0,
        frame_offset: 0,
        decode_pic_idx: 0,
        sequence_bits: 0,
        frame_bits: 0,
        tiling_bits: 0,
        tile_widths: [0; 64],
        tile_heights: [0; 64],
        cdef_bits: 0,
        cdef_y_strength: [0; 8],
        cdef_uv_strength: [0; 8],
        skip_mode_frames: 0,
        base_qindex: 0,
        qp_y_dc_delta_q: 0,
        qp_u_dc_delta_q: 0,
        qp_v_dc_delta_q: 0,
        qp_u_ac_delta_q: 0,
        qp_v_ac_delta_q: 0,
        qm_y: 0,
        qm_u: 0,
        qm_v: 0,
        segmentation_bits: 0,
        segmentation_feature_data: [[0; 8]; 8],
        segmentation_feature_mask: [0; 8],
        loop_filter_level: [0; 2],
        loop_filter_level_u: 0,
        loop_filter_level_v: 0,
        loop_filter_sharpness: 0,
        loop_filter_ref_deltas: [0; 8],
        loop_filter_mode_deltas: [0; 2],
        loop_filter_bits: 0,
        lr_unit_size: [0; 3],
        lr_type: [0; 3],
        primary_ref_frame: 0,
        ref_frame_map: [0; 8],
        layer_bits: 0,
        reserved5: [0; 4],
        ref_frame: [Av1RefFrame {
            width: 0,
            height: 0,
            index: 0,
            reserved: [0; 3],
        }; 7],
        global_motion: [Av1GlobalMotion {
            bits: 0,
            reserved: [0; 3],
            wmmat: [0; 6],
        }; 7],
        film_grain: [0; 116],
        reserved: [0; 7],
    };
}

const _: () = {
    assert!(size_of::<DecodeCaps>() == 88 && offset_of!(DecodeCaps, is_supported) == 24);
    assert!(offset_of!(DecodeCaps, max_width) == 28 && offset_of!(DecodeCaps, min_width) == 40);
    assert!(offset_of!(DecodeCaps, reserved3) == 48);
    assert!(size_of::<DecodeCreateInfo>() == 176 && align_of::<DecodeCreateInfo>() == 8);
    assert!(offset_of!(DecodeCreateInfo, creation_flags) == 32);
    assert!(offset_of!(DecodeCreateInfo, display_area) == 80);
    assert!(offset_of!(DecodeCreateInfo, output_format) == 88);
    assert!(offset_of!(DecodeCreateInfo, target_width) == 96);
    assert!(offset_of!(DecodeCreateInfo, vid_lock) == 120);
    assert!(offset_of!(DecodeCreateInfo, enable_histogram) == 136);
    assert!(size_of::<Av1PicParams>() == 1024 && align_of::<Av1PicParams>() == 4);
    assert!(offset_of!(Av1PicParams, tile_widths) == 28);
    assert!(offset_of!(Av1PicParams, tile_heights) == 156);
    assert!(offset_of!(Av1PicParams, cdef_y_strength) == 285);
    assert!(offset_of!(Av1PicParams, skip_mode_frames) == 301);
    assert!(offset_of!(Av1PicParams, base_qindex) == 302);
    assert!(offset_of!(Av1PicParams, qm_y) == 308);
    assert!(offset_of!(Av1PicParams, segmentation_bits) == 311);
    assert!(offset_of!(Av1PicParams, segmentation_feature_data) == 312);
    assert!(offset_of!(Av1PicParams, segmentation_feature_mask) == 440);
    assert!(offset_of!(Av1PicParams, loop_filter_level) == 448);
    assert!(offset_of!(Av1PicParams, loop_filter_ref_deltas) == 453);
    assert!(offset_of!(Av1PicParams, loop_filter_bits) == 463);
    assert!(offset_of!(Av1PicParams, lr_unit_size) == 464);
    assert!(offset_of!(Av1PicParams, primary_ref_frame) == 470);
    assert!(offset_of!(Av1PicParams, ref_frame_map) == 471);
    assert!(offset_of!(Av1PicParams, layer_bits) == 479);
    assert!(offset_of!(Av1PicParams, ref_frame) == 484);
    assert!(offset_of!(Av1PicParams, global_motion) == 568);
    assert!(offset_of!(Av1PicParams, film_grain) == 764);
    assert!(offset_of!(Av1PicParams, reserved) == 996);
    assert!(size_of::<Av1RefFrame>() == 12 && size_of::<Av1GlobalMotion>() == 28);
    assert!(size_of::<Vc1PicParams>() == 132 && align_of::<Vc1PicParams>() == 4);
    assert!(offset_of!(Vc1PicParams, profile) == 28);
    assert!(offset_of!(Vc1PicParams, panscan_flag) == 72);
    assert!(offset_of!(Vc1PicParams, rangeredfrm) == 128);
    assert!(size_of::<PicParams>() == 4280 && align_of::<PicParams>() == 8);
    assert!(offset_of!(PicParams, field_pic_flag) == 12);
    assert!(offset_of!(PicParams, second_field) == 20);
    assert!(offset_of!(PicParams, bitstream_data) == 32);
    assert!(offset_of!(PicParams, slice_data_offsets) == 48);
    assert!(offset_of!(PicParams, ref_pic_flag) == 56);
    assert!(offset_of!(PicParams, codec_specific) == 184);
    assert!(size_of::<ProcParams>() == 264 && align_of::<ProcParams>() == 8);
    assert!(size_of::<DecodeStatus>() == 192 && offset_of!(DecodeStatus, p_reserved) == 128);
};

#[cfg(test)]
mod tests;
