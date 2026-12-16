// Translated by hand from libva's `va/va_dec_vp9.h` at tag 2.24.1, as `ffi.rs` describes. That
// header's notice:
//
// Copyright (c) 2014 Intel Corporation. All Rights Reserved.
//
// Permission is hereby granted, free of charge, to any person obtaining a
// copy of this software and associated documentation files (the
// "Software"), to deal in the Software without restriction, including
// without limitation the rights to use, copy, modify, merge, publish,
// distribute, sub license, and/or sell copies of the Software, and to
// permit persons to whom the Software is furnished to do so, subject to
// the following conditions:
//
// The above copyright notice and this permission notice (including the
// next paragraph) shall be included in all copies or substantial portions
// of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS
// OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
// MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NON-INFRINGEMENT.
// IN NO EVENT SHALL INTEL AND/OR ITS SUPPLIERS BE LIABLE FOR
// ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT,
// TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE
// SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

//! VP9's decode structures from `va/va_dec_vp9.h`. The bit fields C packs into a `uint32_t` or
//! `uint16_t` are that integer here, built by `crate::vp9`, from the lowest bit up in the order
//! declared, as a C compiler laid them out.

use std::mem::{offset_of, size_of};

use super::Id;

/// `VADecPictureParameterBufferVP9`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct PictureParameterBuffer {
    pub frame_width: u16,
    pub frame_height: u16,
    pub reference_frames: [Id; 8],
    /// `subsampling_x` to `lossless_flag`.
    pub pic_fields: u32,
    pub filter_level: u8,
    pub sharpness_level: u8,
    pub log2_tile_rows: u8,
    pub log2_tile_columns: u8,
    pub frame_header_length_in_bytes: u8,
    pub first_partition_size: u16,
    pub mb_segment_tree_probs: [u8; 7],
    pub segment_pred_probs: [u8; 3],
    pub profile: u8,
    pub bit_depth: u8,
    pub va_reserved: [u32; 8],
}

/// `VASegmentParameterVP9`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct SegmentParameter {
    /// `segment_reference_enabled`, `segment_reference`, `segment_reference_skipped`.
    pub segment_flags: u16,
    /// By reference frame (`INTRA_FRAME` to `ALTREF_FRAME`) and mode delta.
    pub filter_level: [[u8; 2]; 4],
    pub luma_ac_quant_scale: i16,
    pub luma_dc_quant_scale: i16,
    pub chroma_ac_quant_scale: i16,
    pub chroma_dc_quant_scale: i16,
    pub va_reserved: [u32; 4],
}

/// `VASliceParameterBufferVP9`: the whole frame's data, and each segment's parameters.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct SliceParameterBuffer {
    pub slice_data_size: u32,
    pub slice_data_offset: u32,
    pub slice_data_flag: u32,
    pub seg_param: [SegmentParameter; 8],
    pub va_reserved: [u32; 4],
}

// The sizes and offsets a C compiler gives these structures from `va/va_dec_vp9.h` on 64-bit
// targets.
const _: () = {
    assert!(size_of::<PictureParameterBuffer>() == 92);
    assert!(offset_of!(PictureParameterBuffer, reference_frames) == 4);
    assert!(offset_of!(PictureParameterBuffer, pic_fields) == 36);
    assert!(offset_of!(PictureParameterBuffer, filter_level) == 40);
    assert!(offset_of!(PictureParameterBuffer, frame_header_length_in_bytes) == 44);
    assert!(offset_of!(PictureParameterBuffer, first_partition_size) == 46);
    assert!(offset_of!(PictureParameterBuffer, mb_segment_tree_probs) == 48);
    assert!(offset_of!(PictureParameterBuffer, segment_pred_probs) == 55);
    assert!(offset_of!(PictureParameterBuffer, profile) == 58);
    assert!(offset_of!(PictureParameterBuffer, bit_depth) == 59);
    assert!(offset_of!(PictureParameterBuffer, va_reserved) == 60);
    assert!(size_of::<SegmentParameter>() == 36);
    assert!(offset_of!(SegmentParameter, filter_level) == 2);
    assert!(offset_of!(SegmentParameter, luma_ac_quant_scale) == 10);
    assert!(offset_of!(SegmentParameter, chroma_dc_quant_scale) == 16);
    assert!(offset_of!(SegmentParameter, va_reserved) == 20);
    assert!(size_of::<SliceParameterBuffer>() == 316);
    assert!(offset_of!(SliceParameterBuffer, seg_param) == 12);
    assert!(offset_of!(SliceParameterBuffer, va_reserved) == 300);
};
