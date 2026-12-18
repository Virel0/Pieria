// The declarations in this file are translated by hand from the Khronos registry's
// `vulkan_core.h`, `vk_video/vulkan_video_codec_vp9std.h` and
// `vk_video/vulkan_video_codec_vp9std_decode.h` (Vulkan-Headers, tag `vulkan-sdk-1.4.370.0`).
// The headers' notice:
//
// Copyright 2015-2026 The Khronos Group Inc.
//
// SPDX-License-Identifier: Apache-2.0 OR MIT (used here under MIT)
//
// Permission is hereby granted, free of charge, to any person obtaining a copy of this software
// and associated documentation files (the "Software"), to deal in the Software without
// restriction, including without limitation the rights to use, copy, modify, merge, publish,
// distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the
// Software is furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in all copies or
// substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING
// BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
// NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM,
// DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

//! `VK_KHR_video_decode_vp9` and the `vulkan_video_codec_vp9std_decode` 1.0.0 structures it
//! names, declared here as ash's Vulkan 1.3.281 registry predates them
//! (`docs/decisions/vulkan-bindings.md`). Written from the Khronos registry's `vulkan_core.h`,
//! `vk_video/vulkan_video_codec_vp9std.h` and `vk_video/vulkan_video_codec_vp9std_decode.h`
//! (Vulkan-Headers, `vulkan-sdk-1.4.370.0`, Apache-2.0 OR MIT); only what the decoder uses.
//!
//! C bit-fields are given as one `u32` with each flag's bit, as the compilers Pieria's targets
//! use lay them out from the lowest bit, as `encoder/av1/ffi.rs` does. Every structure's size,
//! and the offsets that padding could move, are checked at build time against the C
//! declarations' on 64-bit targets.

use std::ffi::c_void;
use std::ptr;

use ash::vk;

/// `VK_VIDEO_CODEC_OPERATION_DECODE_VP9_BIT_KHR`.
pub(crate) const OPERATION: u32 = 0x0000_0008;
/// `VK_KHR_VIDEO_DECODE_VP9_EXTENSION_NAME`.
pub(crate) const EXTENSION: &std::ffi::CStr = c"VK_KHR_video_decode_vp9";
/// `VK_STD_VULKAN_VIDEO_CODEC_VP9_DECODE_EXTENSION_NAME`.
pub(crate) const STD_HEADER_NAME: &str = "VK_STD_vulkan_video_codec_vp9_decode";
/// `VK_MAX_VIDEO_VP9_REFERENCES_PER_FRAME_KHR`.
pub(crate) const REFERENCES_PER_FRAME: usize = 3;

/// `VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VIDEO_DECODE_VP9_FEATURES_KHR` and the rest, in the
/// registry's order.
const FEATURES: i32 = 1_000_514_000;
const CAPABILITIES: i32 = 1_000_514_001;
const PICTURE_INFO: i32 = 1_000_514_002;
const PROFILE_INFO: i32 = 1_000_514_003;

/// `StdVideoVP9FrameType`'s values.
pub(crate) const FRAME_TYPE_KEY: u32 = 0;
pub(crate) const FRAME_TYPE_NON_KEY: u32 = 1;

/// `StdVideoDecodeVP9PictureInfoFlags`' bits.
pub(crate) mod picture_flags {
    pub(crate) const ERROR_RESILIENT_MODE: u32 = 1 << 0;
    pub(crate) const INTRA_ONLY: u32 = 1 << 1;
    pub(crate) const ALLOW_HIGH_PRECISION_MV: u32 = 1 << 2;
    pub(crate) const REFRESH_FRAME_CONTEXT: u32 = 1 << 3;
    pub(crate) const FRAME_PARALLEL_DECODING_MODE: u32 = 1 << 4;
    pub(crate) const SEGMENTATION_ENABLED: u32 = 1 << 5;
    pub(crate) const SHOW_FRAME: u32 = 1 << 6;
    pub(crate) const USE_PREV_FRAME_MVS: u32 = 1 << 7;
}

/// `StdVideoVP9ColorConfigFlags`' `color_range`.
pub(crate) const COLOR_RANGE: u32 = 1 << 0;

/// `StdVideoVP9LoopFilterFlags`' bits.
pub(crate) mod loop_filter_flags {
    pub(crate) const DELTA_ENABLED: u32 = 1 << 0;
    pub(crate) const DELTA_UPDATE: u32 = 1 << 1;
}

/// `StdVideoVP9SegmentationFlags`' bits.
pub(crate) mod segmentation_flags {
    pub(crate) const UPDATE_MAP: u32 = 1 << 0;
    pub(crate) const TEMPORAL_UPDATE: u32 = 1 << 1;
    pub(crate) const UPDATE_DATA: u32 = 1 << 2;
    pub(crate) const ABS_OR_DELTA_UPDATE: u32 = 1 << 3;
}

/// `VkPhysicalDeviceVideoDecodeVP9FeaturesKHR`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Features {
    pub(crate) s_type: vk::StructureType,
    pub(crate) p_next: *mut c_void,
    pub(crate) video_decode_vp9: vk::Bool32,
}

impl Default for Features {
    fn default() -> Self {
        Self {
            s_type: vk::StructureType::from_raw(FEATURES),
            p_next: ptr::null_mut(),
            video_decode_vp9: vk::FALSE,
        }
    }
}

/// `VkVideoDecodeVP9ProfileInfoKHR`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct ProfileInfo {
    pub(crate) s_type: vk::StructureType,
    pub(crate) p_next: *const c_void,
    /// `StdVideoVP9Profile`, numbered as the bitstream's `Profile`.
    pub(crate) std_profile: u32,
}

impl ProfileInfo {
    /// The profile structure for VP9 profile `profile`.
    pub(crate) fn new(profile: u32) -> Self {
        Self {
            s_type: vk::StructureType::from_raw(PROFILE_INFO),
            p_next: ptr::null(),
            std_profile: profile,
        }
    }
}

/// `VkVideoDecodeVP9CapabilitiesKHR`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Capabilities {
    pub(crate) s_type: vk::StructureType,
    pub(crate) p_next: *mut c_void,
    /// `StdVideoVP9Level`: 0 for level 1.0 to 13 for 6.2.
    pub(crate) max_level: u32,
}

impl Default for Capabilities {
    fn default() -> Self {
        Self {
            s_type: vk::StructureType::from_raw(CAPABILITIES),
            p_next: ptr::null_mut(),
            max_level: 0,
        }
    }
}

/// `VkVideoDecodeVP9PictureInfoKHR`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct PictureInfo {
    pub(crate) s_type: vk::StructureType,
    pub(crate) p_next: *const c_void,
    pub(crate) p_std_picture_info: *const StdPictureInfo,
    /// The DPB slot of `LAST_FRAME`, `GOLDEN_FRAME` and `ALTREF_FRAME`, -1 for none.
    pub(crate) reference_name_slot_indices: [i32; REFERENCES_PER_FRAME],
    pub(crate) uncompressed_header_offset: u32,
    pub(crate) compressed_header_offset: u32,
    pub(crate) tiles_offset: u32,
}

impl Default for PictureInfo {
    fn default() -> Self {
        Self {
            s_type: vk::StructureType::from_raw(PICTURE_INFO),
            p_next: ptr::null(),
            p_std_picture_info: ptr::null(),
            reference_name_slot_indices: [-1; REFERENCES_PER_FRAME],
            uncompressed_header_offset: 0,
            compressed_header_offset: 0,
            tiles_offset: 0,
        }
    }
}

/// `StdVideoVP9ColorConfig`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct StdColorConfig {
    /// [`COLOR_RANGE`].
    pub(crate) flags: u32,
    pub(crate) bit_depth: u8,
    pub(crate) subsampling_x: u8,
    pub(crate) subsampling_y: u8,
    pub(crate) reserved1: u8,
    /// `StdVideoVP9ColorSpace`, numbered as the bitstream's `color_space`.
    pub(crate) color_space: u32,
}

/// `StdVideoVP9LoopFilter`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct StdLoopFilter {
    /// [`loop_filter_flags`].
    pub(crate) flags: u32,
    pub(crate) loop_filter_level: u8,
    pub(crate) loop_filter_sharpness: u8,
    /// Bit i: `update_ref_delta` for `loop_filter_ref_deltas[i]`.
    pub(crate) update_ref_delta: u8,
    pub(crate) loop_filter_ref_deltas: [i8; 4],
    /// Bit i: `update_mode_delta` for `loop_filter_mode_deltas[i]`.
    pub(crate) update_mode_delta: u8,
    pub(crate) loop_filter_mode_deltas: [i8; 2],
}

/// `StdVideoVP9Segmentation`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct StdSegmentation {
    /// [`segmentation_flags`].
    pub(crate) flags: u32,
    pub(crate) segmentation_tree_probs: [u8; 7],
    pub(crate) segmentation_pred_prob: [u8; 3],
    /// Bit j of entry i: `FeatureEnabled[i][j]`.
    pub(crate) feature_enabled: [u8; 8],
    pub(crate) feature_data: [[i16; 4]; 8],
}

/// `StdVideoDecodeVP9PictureInfo`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub(crate) struct StdPictureInfo {
    /// [`picture_flags`].
    pub(crate) flags: u32,
    /// `StdVideoVP9Profile`.
    pub(crate) profile: u32,
    /// [`FRAME_TYPE_KEY`] or [`FRAME_TYPE_NON_KEY`].
    pub(crate) frame_type: u32,
    pub(crate) frame_context_idx: u8,
    pub(crate) reset_frame_context: u8,
    pub(crate) refresh_frame_flags: u8,
    /// Bit i: `ref_frame_sign_bias[i]`, by `INTRA_FRAME` to `ALTREF_FRAME`.
    pub(crate) ref_frame_sign_bias_mask: u8,
    /// `StdVideoVP9InterpolationFilter`, numbered as the bitstream's `interpolation_filter`.
    pub(crate) interpolation_filter: u32,
    pub(crate) base_q_idx: u8,
    pub(crate) delta_q_y_dc: i8,
    pub(crate) delta_q_uv_dc: i8,
    pub(crate) delta_q_uv_ac: i8,
    pub(crate) tile_cols_log2: u8,
    pub(crate) tile_rows_log2: u8,
    pub(crate) reserved1: [u16; 3],
    pub(crate) p_color_config: *const StdColorConfig,
    pub(crate) p_loop_filter: *const StdLoopFilter,
    pub(crate) p_segmentation: *const StdSegmentation,
}

// The sizes and offsets the registry's C declarations have on 64-bit targets.
#[cfg(target_pointer_width = "64")]
const _: () = {
    use std::mem::offset_of;
    assert!(size_of::<Features>() == 24);
    assert!(size_of::<ProfileInfo>() == 24);
    assert!(size_of::<Capabilities>() == 24);
    assert!(size_of::<PictureInfo>() == 48);
    assert!(offset_of!(PictureInfo, reference_name_slot_indices) == 24);
    assert!(offset_of!(PictureInfo, tiles_offset) == 44);
    assert!(size_of::<StdColorConfig>() == 12);
    assert!(offset_of!(StdColorConfig, color_space) == 8);
    assert!(size_of::<StdLoopFilter>() == 16);
    assert!(offset_of!(StdLoopFilter, loop_filter_ref_deltas) == 7);
    assert!(offset_of!(StdLoopFilter, update_mode_delta) == 11);
    assert!(offset_of!(StdLoopFilter, loop_filter_mode_deltas) == 12);
    assert!(size_of::<StdSegmentation>() == 88);
    assert!(offset_of!(StdSegmentation, segmentation_pred_prob) == 11);
    assert!(offset_of!(StdSegmentation, feature_enabled) == 14);
    assert!(offset_of!(StdSegmentation, feature_data) == 22);
    assert!(size_of::<StdPictureInfo>() == 56);
    assert!(offset_of!(StdPictureInfo, frame_context_idx) == 12);
    assert!(offset_of!(StdPictureInfo, interpolation_filter) == 16);
    assert!(offset_of!(StdPictureInfo, base_q_idx) == 20);
    assert!(offset_of!(StdPictureInfo, tile_rows_log2) == 25);
    assert!(offset_of!(StdPictureInfo, reserved1) == 26);
    assert!(offset_of!(StdPictureInfo, p_color_config) == 32);
    assert!(offset_of!(StdPictureInfo, p_segmentation) == 48);
};
