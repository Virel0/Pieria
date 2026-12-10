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
use std::mem::size_of;

#[cfg(not(target_pointer_width = "64"))]
compile_error!("libva's structures are laid out here for 64-bit targets only");

/// `VADisplay`.
pub(crate) type Display = *mut c_void;
/// `VAStatus`.
pub(crate) type Status = c_int;

/// `VA_STATUS_SUCCESS`.
pub(crate) const STATUS_SUCCESS: Status = 0;

/// `VAProfile` values, as the header numbers them.
pub(crate) mod profile {
    pub(crate) const H264_MAIN: i32 = 6;
    pub(crate) const H264_HIGH: i32 = 7;
    pub(crate) const H264_CONSTRAINED_BASELINE: i32 = 13;
    pub(crate) const HEVC_MAIN: i32 = 17;
    pub(crate) const HEVC_MAIN_10: i32 = 18;
    pub(crate) const AV1_PROFILE_0: i32 = 32;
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

const _: () = assert!(size_of::<ConfigAttrib>() == 8);
