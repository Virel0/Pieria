// The declarations in this file are translated by hand from libva's public headers `va/va.h` and
// `va/drm/va_drm.h`, as published in the intel/libva repository at tag 2.24.1 (commit
// 710eb465c627, VA-API 1.24). Only what Pieria uses is translated. The headers' notice:
//
// Copyright (c) 2007-2009 Intel Corporation. All Rights Reserved.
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
//
// (`va/drm/va_drm.h` carries the same notice, "Copyright (c) 2012 Intel Corporation".)

//! libva's interface as `#[repr(C)]` Rust, for 64-bit targets. The structures' sizes are checked
//! at build time against the values the headers give on x86-64 Linux, so a slip in the
//! translation fails the build instead of corrupting the driver's memory. C enums are `int`, so
//! profiles, entrypoints and attribute types are `i32` constants here rather than Rust enums: a
//! driver may answer with a value this build has no name for.

use std::ffi::{c_char, c_int, c_void};
use std::mem::{offset_of, size_of};

pub(crate) mod enc;
pub(crate) mod enc_h264;
pub(crate) mod enc_hevc;
pub(crate) mod h264;
pub(crate) mod hevc;
pub(crate) mod mpeg2;
pub(crate) mod vc1;
pub(crate) mod vp9;
pub(crate) mod vpp;

#[cfg(not(target_pointer_width = "64"))]
compile_error!("libva's structures are laid out here for 64-bit targets only");

/// `VADisplay`.
pub(crate) type Display = *mut c_void;
/// `VAStatus`.
pub(crate) type Status = c_int;

/// `VA_STATUS_SUCCESS`.
pub(crate) const STATUS_SUCCESS: Status = 0;
/// `VA_STATUS_ERROR_ALLOCATION_FAILED`.
pub(crate) const STATUS_ALLOCATION_FAILED: Status = 0x02;
/// `VA_STATUS_ERROR_DECODING_ERROR`.
pub(crate) const STATUS_DECODING_ERROR: Status = 0x17;

/// `VAProfile` values, as the header numbers them.
pub(crate) mod profile {
    pub(crate) const MPEG2_SIMPLE: i32 = 0;
    pub(crate) const MPEG2_MAIN: i32 = 1;
    pub(crate) const VC1_SIMPLE: i32 = 8;
    pub(crate) const VC1_MAIN: i32 = 9;
    pub(crate) const VC1_ADVANCED: i32 = 10;
    pub(crate) const H264_MAIN: i32 = 6;
    pub(crate) const H264_HIGH: i32 = 7;
    pub(crate) const H264_CONSTRAINED_BASELINE: i32 = 13;
    pub(crate) const HEVC_MAIN: i32 = 17;
    pub(crate) const HEVC_MAIN_10: i32 = 18;
    pub(crate) const AV1_PROFILE_0: i32 = 32;
    pub(crate) const VP9_PROFILE_0: i32 = 19;
    pub(crate) const VP9_PROFILE_2: i32 = 21;
}

/// `VAEntrypoint` values.
pub(crate) mod entrypoint {
    /// `VAEntrypointVLD`: decoding from the bitstream.
    pub(crate) const VLD: i32 = 1;
    pub(crate) const ENC_SLICE: i32 = 6;
    pub(crate) const ENC_PICTURE: i32 = 7;
    pub(crate) const ENC_SLICE_LP: i32 = 8;
    pub(crate) const VIDEO_PROC: i32 = 10;
}

/// `VAConfigAttribType` values.
pub(crate) mod attrib {
    pub(crate) const RT_FORMAT: i32 = 0;
    pub(crate) const MAX_PICTURE_WIDTH: i32 = 18;
    pub(crate) const MAX_PICTURE_HEIGHT: i32 = 19;
}

/// `VA_ATTRIB_NOT_SUPPORTED`: an attribute's value where the driver doesn't support it.
pub(crate) const ATTRIB_NOT_SUPPORTED: u32 = 0x8000_0000;

/// `VA_RT_FORMAT_*` bits of `VAConfigAttribRTFormat`.
pub(crate) mod rt_format {
    pub(crate) const YUV420: u32 = 0x1;
    pub(crate) const YUV422: u32 = 0x2;
    pub(crate) const YUV444: u32 = 0x4;
    pub(crate) const YUV411: u32 = 0x8;
    pub(crate) const YUV400: u32 = 0x10;
    pub(crate) const YUV420_10: u32 = 0x100;
    pub(crate) const YUV422_10: u32 = 0x200;
    pub(crate) const YUV444_10: u32 = 0x400;
    pub(crate) const YUV420_12: u32 = 0x1000;
    pub(crate) const YUV422_12: u32 = 0x2000;
    pub(crate) const YUV444_12: u32 = 0x4000;
}

/// `VAConfigAttrib`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ConfigAttrib {
    /// `VAConfigAttribType`.
    pub type_: i32,
    /// OR'd flags, or [`ATTRIB_NOT_SUPPORTED`].
    pub value: u32,
}

/// `VAGenericID`: configs, contexts, surfaces, buffers and images.
pub(crate) type Id = u32;
/// `VA_INVALID_ID` and `VA_INVALID_SURFACE`.
pub(crate) const INVALID_ID: Id = 0xffff_ffff;
/// `VA_PROGRESSIVE`, a `vaCreateContext` flag.
pub(crate) const PROGRESSIVE: c_int = 0x1;

/// `VABufferType` values.
pub(crate) mod buffer {
    pub(crate) const PICTURE_PARAMETER: i32 = 0;
    pub(crate) const IQ_MATRIX: i32 = 1;
    pub(crate) const BIT_PLANE: i32 = 2;
    pub(crate) const SLICE_PARAMETER: i32 = 4;
    pub(crate) const SLICE_DATA: i32 = 5;
}

/// `VA_SLICE_DATA_FLAG_ALL`: the whole slice is in the buffer.
pub(crate) const SLICE_DATA_FLAG_ALL: u32 = 0;

/// `VA_FOURCC_NV12` and `VA_FOURCC_P010`.
pub(crate) const FOURCC_NV12: u32 = 0x3231_564e;
pub(crate) const FOURCC_P010: u32 = 0x3031_3050;

/// `VAImageFormat`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct ImageFormat {
    pub fourcc: u32,
    pub byte_order: u32,
    pub bits_per_pixel: u32,
    pub depth: u32,
    pub red_mask: u32,
    pub green_mask: u32,
    pub blue_mask: u32,
    pub alpha_mask: u32,
    pub va_reserved: [u32; 4],
}

/// `VAImage`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Image {
    pub image_id: Id,
    pub format: ImageFormat,
    pub buf: Id,
    pub width: u16,
    pub height: u16,
    pub data_size: u32,
    pub num_planes: u32,
    pub pitches: [u32; 3],
    pub offsets: [u32; 3],
    pub num_palette_entries: i32,
    pub entry_bytes: i32,
    pub component_order: [i8; 4],
    pub va_reserved: [u32; 4],
}

/// `VAMessageCallback`.
pub(crate) type MessageCallback = unsafe extern "C" fn(*mut c_void, *const c_char);

/// `vaGetDisplayDRM`, from libva-drm.
pub(crate) type GetDisplayDrm = unsafe extern "C" fn(c_int) -> Display;
/// `vaSetErrorCallback` and `vaSetInfoCallback`.
pub(crate) type SetCallback =
    unsafe extern "C" fn(Display, Option<MessageCallback>, *mut c_void) -> Option<MessageCallback>;
/// `vaInitialize`.
pub(crate) type Initialize = unsafe extern "C" fn(Display, *mut c_int, *mut c_int) -> Status;
/// `vaTerminate`.
pub(crate) type Terminate = unsafe extern "C" fn(Display) -> Status;
/// `vaQueryVendorString`.
pub(crate) type QueryVendorString = unsafe extern "C" fn(Display) -> *const c_char;
/// `vaMaxNumProfiles` and `vaMaxNumEntrypoints`.
pub(crate) type MaxNum = unsafe extern "C" fn(Display) -> c_int;
/// `vaQueryConfigProfiles`.
pub(crate) type QueryConfigProfiles = unsafe extern "C" fn(Display, *mut i32, *mut c_int) -> Status;
/// `vaQueryConfigEntrypoints`.
pub(crate) type QueryConfigEntrypoints =
    unsafe extern "C" fn(Display, i32, *mut i32, *mut c_int) -> Status;
/// `vaGetConfigAttributes`.
pub(crate) type GetConfigAttributes =
    unsafe extern "C" fn(Display, i32, i32, *mut ConfigAttrib, c_int) -> Status;

/// `vaCreateConfig`.
pub(crate) type CreateConfig =
    unsafe extern "C" fn(Display, i32, i32, *mut ConfigAttrib, c_int, *mut Id) -> Status;
/// `vaDestroyConfig`, `vaDestroyContext`, `vaDestroyBuffer`, `vaDestroyImage`,
/// `vaSyncSurface` and `vaUnmapBuffer`: a display and one ID.
pub(crate) type WithId = unsafe extern "C" fn(Display, Id) -> Status;
/// `vaCreateSurfaces`.
pub(crate) type CreateSurfaces =
    unsafe extern "C" fn(Display, u32, u32, u32, *mut Id, u32, *mut c_void, u32) -> Status;
/// `vaDestroySurfaces`.
pub(crate) type DestroySurfaces = unsafe extern "C" fn(Display, *mut Id, c_int) -> Status;
/// `vaCreateContext`.
pub(crate) type CreateContext =
    unsafe extern "C" fn(Display, Id, c_int, c_int, c_int, *mut Id, c_int, *mut Id) -> Status;
/// `vaCreateBuffer`.
pub(crate) type CreateBuffer =
    unsafe extern "C" fn(Display, Id, i32, u32, u32, *mut c_void, *mut Id) -> Status;
/// `vaMapBuffer`.
pub(crate) type MapBuffer = unsafe extern "C" fn(Display, Id, *mut *mut c_void) -> Status;
/// `vaBeginPicture`.
pub(crate) type BeginPicture = unsafe extern "C" fn(Display, Id, Id) -> Status;
/// `vaRenderPicture`.
pub(crate) type RenderPicture = unsafe extern "C" fn(Display, Id, *mut Id, c_int) -> Status;
/// `vaEndPicture`.
pub(crate) type EndPicture = unsafe extern "C" fn(Display, Id) -> Status;
/// `vaQueryImageFormats`.
pub(crate) type QueryImageFormats =
    unsafe extern "C" fn(Display, *mut ImageFormat, *mut c_int) -> Status;
/// `vaCreateImage`.
pub(crate) type CreateImage =
    unsafe extern "C" fn(Display, *mut ImageFormat, c_int, c_int, *mut Image) -> Status;
/// `vaDeriveImage`.
pub(crate) type DeriveImage = unsafe extern "C" fn(Display, Id, *mut Image) -> Status;
/// `vaGetImage`.
pub(crate) type GetImage = unsafe extern "C" fn(Display, Id, c_int, c_int, u32, u32, Id) -> Status;
/// `vaPutImage`.
pub(crate) type PutImage =
    unsafe extern "C" fn(Display, Id, Id, c_int, c_int, u32, u32, c_int, c_int, u32, u32) -> Status;

const _: () = assert!(size_of::<ConfigAttrib>() == 8);
const _: () = assert!(size_of::<ImageFormat>() == 48);
const _: () = {
    assert!(size_of::<Image>() == 120);
    assert!(offset_of!(Image, buf) == 52);
    assert!(offset_of!(Image, data_size) == 60);
    assert!(offset_of!(Image, pitches) == 68);
    assert!(offset_of!(Image, offsets) == 80);
    assert!(offset_of!(Image, component_order) == 100);
};
