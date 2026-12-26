// Translated by hand from libva's `va/va_vpp.h` at tag 2.24.1, as `ffi.rs` describes. That
// header's notice:
//
// Copyright (c) 2007-2011 Intel Corporation. All Rights Reserved.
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

//! Video processing's structures from `va/va_vpp.h`, and `VARectangle` from `va/va.h`.

use std::ffi::c_void;
use std::mem::{offset_of, size_of};
use std::ptr;

use super::{INVALID_ID, Id};

/// `VAProfileNone`, the profile video processing is listed under.
pub(crate) const PROFILE_NONE: i32 = -1;
/// `VAProcPipelineParameterBufferType`.
pub(crate) const PIPELINE_PARAMETER: i32 = 41;
/// `VAProcColorStandardBT709`.
pub(crate) const COLOR_STANDARD_BT709: i32 = 2;
/// `VA_FILTER_SCALING_*`, from `va/va.h`.
pub(crate) const FILTER_SCALING_DEFAULT: u32 = 0;
pub(crate) const FILTER_SCALING_HQ: u32 = 0x200;

/// `VA_SOURCE_RANGE_*`.
pub(crate) const RANGE_REDUCED: u8 = 1;
pub(crate) const RANGE_FULL: u8 = 2;

/// `VA_CHROMA_SITING_*` bits: one of the first three with one of the last two.
pub(crate) mod siting {
    pub(crate) const TOP: u8 = 0x01;
    pub(crate) const MIDDLE: u8 = 0x02;
    pub(crate) const BOTTOM: u8 = 0x03;
    pub(crate) const LEFT: u8 = 0x04;
    pub(crate) const CENTER: u8 = 0x08;
}

/// `VARectangle`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Rectangle {
    pub x: i16,
    pub y: i16,
    pub width: u16,
    pub height: u16,
}

/// `VAProcColorProperties`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct ColorProperties {
    pub chroma_sample_location: u8,
    pub color_range: u8,
    pub colour_primaries: u8,
    pub transfer_characteristics: u8,
    pub matrix_coefficients: u8,
    pub reserved: [u8; 3],
}

/// `VAProcPipelineParameterBuffer`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub(crate) struct PipelineParameter {
    pub surface: Id,
    pub surface_region: *const Rectangle,
    pub surface_color_standard: i32,
    pub output_region: *const Rectangle,
    pub output_background_color: u32,
    pub output_color_standard: i32,
    pub pipeline_flags: u32,
    pub filter_flags: u32,
    pub filters: *mut Id,
    pub num_filters: u32,
    pub forward_references: *mut Id,
    pub num_forward_references: u32,
    pub backward_references: *mut Id,
    pub num_backward_references: u32,
    pub rotation_state: u32,
    pub blend_state: *const c_void,
    pub mirror_state: u32,
    pub additional_outputs: *mut Id,
    pub num_additional_outputs: u32,
    pub input_surface_flag: u32,
    pub output_surface_flag: u32,
    pub input_color_properties: ColorProperties,
    pub output_color_properties: ColorProperties,
    pub processing_mode: i32,
    pub output_hdr_metadata: *mut c_void,
    pub va_reserved: [u32; 16],
}

impl Default for PipelineParameter {
    fn default() -> Self {
        Self {
            surface: INVALID_ID,
            surface_region: ptr::null(),
            surface_color_standard: 0,
            output_region: ptr::null(),
            output_background_color: 0,
            output_color_standard: 0,
            pipeline_flags: 0,
            filter_flags: 0,
            filters: ptr::null_mut(),
            num_filters: 0,
            forward_references: ptr::null_mut(),
            num_forward_references: 0,
            backward_references: ptr::null_mut(),
            num_backward_references: 0,
            rotation_state: 0,
            blend_state: ptr::null(),
            mirror_state: 0,
            additional_outputs: ptr::null_mut(),
            num_additional_outputs: 0,
            input_surface_flag: 0,
            output_surface_flag: 0,
            input_color_properties: ColorProperties::default(),
            output_color_properties: ColorProperties::default(),
            processing_mode: 0,
            output_hdr_metadata: ptr::null_mut(),
            va_reserved: [0; 16],
        }
    }
}

const _: () = assert!(size_of::<Rectangle>() == 8);
const _: () = assert!(size_of::<ColorProperties>() == 8);
const _: () = {
    assert!(size_of::<PipelineParameter>() == 224);
    assert!(offset_of!(PipelineParameter, surface_region) == 8);
    assert!(offset_of!(PipelineParameter, output_region) == 24);
    assert!(offset_of!(PipelineParameter, filter_flags) == 44);
    assert!(offset_of!(PipelineParameter, filters) == 48);
    assert!(offset_of!(PipelineParameter, forward_references) == 64);
    assert!(offset_of!(PipelineParameter, backward_references) == 80);
    assert!(offset_of!(PipelineParameter, blend_state) == 96);
    assert!(offset_of!(PipelineParameter, additional_outputs) == 112);
    assert!(offset_of!(PipelineParameter, input_color_properties) == 132);
    assert!(offset_of!(PipelineParameter, processing_mode) == 148);
    assert!(offset_of!(PipelineParameter, output_hdr_metadata) == 152);
};
