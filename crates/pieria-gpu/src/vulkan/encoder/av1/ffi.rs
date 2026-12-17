// The declarations in this file are translated by hand from the Khronos registry's
// `vulkan_core.h` and `vk_video/vulkan_video_codec_av1std_encode.h` (Vulkan-Headers, tag
// `vulkan-sdk-1.4.370.0`). The headers' notice:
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

//! `VK_KHR_video_encode_av1` and the `vulkan_video_codec_av1std_encode` 1.0.0 structures it
//! names, declared here as ash's Vulkan 1.3.281 registry predates them
//! (`docs/decisions/vulkan-bindings.md`). Written from the Khronos registry's
//! `vulkan_core.h` and `vk_video/vulkan_video_codec_av1std_encode.h` (Vulkan-Headers,
//! `vulkan-sdk-1.4.370.0`, Apache-2.0 OR MIT) and the Vulkan specification's AV1 encode chapter;
//! only what the encoder uses. The structures shared with AV1 decoding
//! (`StdVideoAV1SequenceHeader`, `StdVideoAV1Quantization` and the rest) are ash's: that header
//! is the same in both registries but for its comments.
//!
//! C bit-fields are given as one `u32` with each flag's bit, as the compilers Pieria's targets
//! use lay them out from the lowest bit, which is also how ash's generated flags lie. Every
//! structure's size and the offsets that padding could move are checked at build time against
//! the C declarations' on 64-bit targets.

use std::ffi::c_void;
use std::ptr;

use ash::vk;
use ash::vk::native as std_video;

/// `VK_VIDEO_CODEC_OPERATION_ENCODE_AV1_BIT_KHR`.
pub(crate) const OPERATION: u32 = 0x0004_0000;
/// `VK_KHR_VIDEO_ENCODE_AV1_EXTENSION_NAME`.
pub(crate) const EXTENSION: &std::ffi::CStr = c"VK_KHR_video_encode_av1";
/// `VK_STD_VULKAN_VIDEO_CODEC_AV1_ENCODE_EXTENSION_NAME`.
pub(crate) const STD_HEADER_NAME: &str = "VK_STD_vulkan_video_codec_av1_encode";

/// `VK_STRUCTURE_TYPE_VIDEO_ENCODE_AV1_CAPABILITIES_KHR` and the rest, in the registry's order.
const CAPABILITIES: i32 = 1_000_513_000;
const SESSION_PARAMETERS_CREATE_INFO: i32 = 1_000_513_001;
const PICTURE_INFO: i32 = 1_000_513_002;
const DPB_SLOT_INFO: i32 = 1_000_513_003;
const FEATURES: i32 = 1_000_513_004;
const PROFILE_INFO: i32 = 1_000_513_005;
const RATE_CONTROL_INFO: i32 = 1_000_513_006;
const RATE_CONTROL_LAYER_INFO: i32 = 1_000_513_007;
const SESSION_CREATE_INFO: i32 = 1_000_513_009;
const GOP_REMAINING_FRAME_INFO: i32 = 1_000_513_010;

/// `VkVideoEncodeAV1PredictionModeKHR`'s intra-only and single reference modes.
pub(crate) const PREDICTION_INTRA_ONLY: i32 = 0;
pub(crate) const PREDICTION_SINGLE_REFERENCE: i32 = 1;
/// `VkVideoEncodeAV1RateControlGroupKHR`'s intra and predictive groups.
pub(crate) const GROUP_INTRA: i32 = 0;
pub(crate) const GROUP_PREDICTIVE: i32 = 1;
/// `VK_VIDEO_ENCODE_AV1_RATE_CONTROL_REGULAR_GOP_BIT_KHR`.
pub(crate) const RATE_CONTROL_REGULAR_GOP: u32 = 0x1;

/// `StdVideoEncodeAV1PictureInfoFlags`' bits that Pieria sets.
pub(crate) mod picture_flags {
    /// `error_resilient_mode`.
    pub(crate) const ERROR_RESILIENT_MODE: u32 = 1 << 0;
    /// `show_frame`.
    pub(crate) const SHOW_FRAME: u32 = 1 << 27;
    /// `showable_frame`.
    pub(crate) const SHOWABLE_FRAME: u32 = 1 << 28;
}

/// `VkPhysicalDeviceVideoEncodeAV1FeaturesKHR`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Features {
    pub(crate) s_type: vk::StructureType,
    pub(crate) p_next: *mut c_void,
    pub(crate) video_encode_av1: vk::Bool32,
}

impl Default for Features {
    fn default() -> Self {
        Self {
            s_type: vk::StructureType::from_raw(FEATURES),
            p_next: ptr::null_mut(),
            video_encode_av1: vk::FALSE,
        }
    }
}

/// `VkVideoEncodeAV1CapabilitiesKHR`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Capabilities {
    pub(crate) s_type: vk::StructureType,
    pub(crate) p_next: *mut c_void,
    pub(crate) flags: u32,
    pub(crate) max_level: u32,
    pub(crate) coded_picture_alignment: vk::Extent2D,
    pub(crate) max_tiles: vk::Extent2D,
    pub(crate) min_tile_size: vk::Extent2D,
    pub(crate) max_tile_size: vk::Extent2D,
    pub(crate) superblock_sizes: u32,
    pub(crate) max_single_reference_count: u32,
    pub(crate) single_reference_name_mask: u32,
    pub(crate) max_unidirectional_compound_reference_count: u32,
    pub(crate) max_unidirectional_compound_group1_reference_count: u32,
    pub(crate) unidirectional_compound_reference_name_mask: u32,
    pub(crate) max_bidirectional_compound_reference_count: u32,
    pub(crate) max_bidirectional_compound_group1_reference_count: u32,
    pub(crate) max_bidirectional_compound_group2_reference_count: u32,
    pub(crate) bidirectional_compound_reference_name_mask: u32,
    pub(crate) max_temporal_layer_count: u32,
    pub(crate) max_spatial_layer_count: u32,
    pub(crate) max_operating_points: u32,
    pub(crate) min_q_index: u32,
    pub(crate) max_q_index: u32,
    pub(crate) prefers_gop_remaining_frames: vk::Bool32,
    pub(crate) requires_gop_remaining_frames: vk::Bool32,
    pub(crate) std_syntax_flags: u32,
}

impl Default for Capabilities {
    fn default() -> Self {
        let zero = vk::Extent2D::default();
        Self {
            s_type: vk::StructureType::from_raw(CAPABILITIES),
            p_next: ptr::null_mut(),
            flags: 0,
            max_level: 0,
            coded_picture_alignment: zero,
            max_tiles: zero,
            min_tile_size: zero,
            max_tile_size: zero,
            superblock_sizes: 0,
            max_single_reference_count: 0,
            single_reference_name_mask: 0,
            max_unidirectional_compound_reference_count: 0,
            max_unidirectional_compound_group1_reference_count: 0,
            unidirectional_compound_reference_name_mask: 0,
            max_bidirectional_compound_reference_count: 0,
            max_bidirectional_compound_group1_reference_count: 0,
            max_bidirectional_compound_group2_reference_count: 0,
            bidirectional_compound_reference_name_mask: 0,
            max_temporal_layer_count: 0,
            max_spatial_layer_count: 0,
            max_operating_points: 0,
            min_q_index: 0,
            max_q_index: 0,
            prefers_gop_remaining_frames: vk::FALSE,
            requires_gop_remaining_frames: vk::FALSE,
            std_syntax_flags: 0,
        }
    }
}

/// `VkVideoEncodeAV1ProfileInfoKHR`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct ProfileInfo {
    pub(crate) s_type: vk::StructureType,
    pub(crate) p_next: *const c_void,
    pub(crate) std_profile: u32,
}

impl ProfileInfo {
    /// AV1's Main profile, chaining `next`.
    pub(crate) fn main(next: *const c_void) -> Self {
        Self {
            s_type: vk::StructureType::from_raw(PROFILE_INFO),
            p_next: next,
            std_profile: std_video::StdVideoAV1Profile_STD_VIDEO_AV1_PROFILE_MAIN,
        }
    }
}

/// `VkVideoEncodeAV1SessionCreateInfoKHR`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct SessionCreateInfo {
    pub(crate) s_type: vk::StructureType,
    pub(crate) p_next: *const c_void,
    pub(crate) use_max_level: vk::Bool32,
    pub(crate) max_level: u32,
}

impl SessionCreateInfo {
    /// A session whose streams stay within `seq_level_idx` `level`.
    pub(crate) fn at_most(level: u32) -> Self {
        Self {
            s_type: vk::StructureType::from_raw(SESSION_CREATE_INFO),
            p_next: ptr::null(),
            use_max_level: vk::TRUE,
            max_level: level,
        }
    }
}

/// `StdVideoEncodeAV1OperatingPointInfo`, its flags as bits.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct StdOperatingPointInfo {
    pub(crate) flags: u32,
    pub(crate) operating_point_idc: u16,
    pub(crate) seq_level_idx: u8,
    pub(crate) seq_tier: u8,
    pub(crate) decoder_buffer_delay: u32,
    pub(crate) encoder_buffer_delay: u32,
    pub(crate) initial_display_delay_minus_1: u8,
}

/// `VkVideoEncodeAV1SessionParametersCreateInfoKHR`; Pieria gives no decoder model.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct SessionParametersCreateInfo {
    pub(crate) s_type: vk::StructureType,
    pub(crate) p_next: *const c_void,
    pub(crate) p_std_sequence_header: *const std_video::StdVideoAV1SequenceHeader,
    pub(crate) p_std_decoder_model_info: *const c_void,
    pub(crate) std_operating_point_count: u32,
    pub(crate) p_std_operating_points: *const StdOperatingPointInfo,
}

impl SessionParametersCreateInfo {
    /// The parameters holding `header` and the operating points `points`, whose addresses
    /// must stay valid while the structure is used.
    pub(crate) fn new(
        header: &std_video::StdVideoAV1SequenceHeader,
        points: &[StdOperatingPointInfo],
    ) -> Self {
        Self {
            s_type: vk::StructureType::from_raw(SESSION_PARAMETERS_CREATE_INFO),
            p_next: ptr::null(),
            p_std_sequence_header: header,
            p_std_decoder_model_info: ptr::null(),
            std_operating_point_count: u32::try_from(points.len()).unwrap_or(0),
            p_std_operating_points: points.as_ptr(),
        }
    }
}

/// `StdVideoEncodeAV1PictureInfo`, its flags as bits; the extension header and buffer removal
/// times are never given.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct StdPictureInfo {
    pub(crate) flags: u32,
    pub(crate) frame_type: u32,
    pub(crate) frame_presentation_time: u32,
    pub(crate) current_frame_id: u32,
    pub(crate) order_hint: u8,
    pub(crate) primary_ref_frame: u8,
    pub(crate) refresh_frame_flags: u8,
    pub(crate) coded_denom: u8,
    pub(crate) render_width_minus_1: u16,
    pub(crate) render_height_minus_1: u16,
    pub(crate) interpolation_filter: u32,
    pub(crate) tx_mode: u32,
    pub(crate) delta_q_res: u8,
    pub(crate) delta_lf_res: u8,
    pub(crate) ref_order_hint: [u8; 8],
    pub(crate) ref_frame_idx: [i8; 7],
    pub(crate) reserved1: [u8; 3],
    pub(crate) delta_frame_id_minus_1: [u32; 7],
    pub(crate) p_tile_info: *const std_video::StdVideoAV1TileInfo,
    pub(crate) p_quantization: *const std_video::StdVideoAV1Quantization,
    pub(crate) p_segmentation: *const std_video::StdVideoAV1Segmentation,
    pub(crate) p_loop_filter: *const std_video::StdVideoAV1LoopFilter,
    pub(crate) p_cdef: *const std_video::StdVideoAV1CDEF,
    pub(crate) p_loop_restoration: *const std_video::StdVideoAV1LoopRestoration,
    pub(crate) p_global_motion: *const std_video::StdVideoAV1GlobalMotion,
    pub(crate) p_extension_header: *const c_void,
    pub(crate) p_buffer_removal_times: *const u32,
}

/// `StdVideoEncodeAV1ReferenceInfo`, its flags as bits; no extension header.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct StdReferenceInfo {
    pub(crate) flags: u32,
    pub(crate) ref_frame_id: u32,
    pub(crate) frame_type: u32,
    pub(crate) order_hint: u8,
    pub(crate) reserved1: [u8; 3],
    pub(crate) p_extension_header: *const c_void,
}

/// `VkVideoEncodeAV1PictureInfoKHR`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct PictureInfo {
    pub(crate) s_type: vk::StructureType,
    pub(crate) p_next: *const c_void,
    pub(crate) prediction_mode: i32,
    pub(crate) rate_control_group: i32,
    pub(crate) constant_q_index: u32,
    pub(crate) p_std_picture_info: *const StdPictureInfo,
    pub(crate) reference_name_slot_indices: [i32; 7],
    pub(crate) primary_reference_cdf_only: vk::Bool32,
    pub(crate) generate_obu_extension_header: vk::Bool32,
}

impl Default for PictureInfo {
    fn default() -> Self {
        Self {
            s_type: vk::StructureType::from_raw(PICTURE_INFO),
            p_next: ptr::null(),
            prediction_mode: PREDICTION_INTRA_ONLY,
            rate_control_group: GROUP_INTRA,
            constant_q_index: 0,
            p_std_picture_info: ptr::null(),
            reference_name_slot_indices: [-1; 7],
            primary_reference_cdf_only: vk::FALSE,
            generate_obu_extension_header: vk::FALSE,
        }
    }
}

/// `VkVideoEncodeAV1DpbSlotInfoKHR`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct DpbSlotInfo {
    pub(crate) s_type: vk::StructureType,
    pub(crate) p_next: *const c_void,
    pub(crate) p_std_reference_info: *const StdReferenceInfo,
}

impl DpbSlotInfo {
    /// The slot information pointing at `info`.
    pub(crate) fn new(info: &StdReferenceInfo) -> Self {
        Self {
            s_type: vk::StructureType::from_raw(DPB_SLOT_INFO),
            p_next: ptr::null(),
            p_std_reference_info: info,
        }
    }
}

/// `VkVideoEncodeAV1GopRemainingFrameInfoKHR`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct GopRemainingFrameInfo {
    pub(crate) s_type: vk::StructureType,
    pub(crate) p_next: *const c_void,
    pub(crate) use_gop_remaining_frames: vk::Bool32,
    pub(crate) gop_remaining_intra: u32,
    pub(crate) gop_remaining_predictive: u32,
    pub(crate) gop_remaining_bipredictive: u32,
}

impl GopRemainingFrameInfo {
    /// `intra` intra frames and `predictive` predicted ones left in the group, none
    /// bipredictive.
    pub(crate) fn new(intra: u32, predictive: u32) -> Self {
        Self {
            s_type: vk::StructureType::from_raw(GOP_REMAINING_FRAME_INFO),
            p_next: ptr::null(),
            use_gop_remaining_frames: vk::TRUE,
            gop_remaining_intra: intra,
            gop_remaining_predictive: predictive,
            gop_remaining_bipredictive: 0,
        }
    }
}

/// `VkVideoEncodeAV1RateControlInfoKHR`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct RateControlInfo {
    pub(crate) s_type: vk::StructureType,
    pub(crate) p_next: *const c_void,
    pub(crate) flags: u32,
    pub(crate) gop_frame_count: u32,
    pub(crate) key_frame_period: u32,
    pub(crate) consecutive_bipredictive_frame_count: u32,
    pub(crate) temporal_layer_count: u32,
}

impl RateControlInfo {
    /// A regular group of `gop` frames, a key frame then predicted frames, one temporal layer.
    /// No reference pattern is named: each predicted frame reads the key frame, which neither
    /// the flat pattern (each reads the one before) nor the dyadic one describes.
    pub(crate) fn regular(gop: u32) -> Self {
        Self {
            s_type: vk::StructureType::from_raw(RATE_CONTROL_INFO),
            p_next: ptr::null(),
            flags: RATE_CONTROL_REGULAR_GOP,
            gop_frame_count: gop,
            key_frame_period: gop,
            consecutive_bipredictive_frame_count: 0,
            temporal_layer_count: 1,
        }
    }
}

/// `VkVideoEncodeAV1QIndexKHR`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct QIndex {
    pub(crate) intra_q_index: u32,
    pub(crate) predictive_q_index: u32,
    pub(crate) bipredictive_q_index: u32,
}

/// `VkVideoEncodeAV1FrameSizeKHR`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct FrameSize {
    pub(crate) intra_frame_size: u32,
    pub(crate) predictive_frame_size: u32,
    pub(crate) bipredictive_frame_size: u32,
}

/// `VkVideoEncodeAV1RateControlLayerInfoKHR`: Pieria clamps neither quantizer nor frame size.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct RateControlLayerInfo {
    pub(crate) s_type: vk::StructureType,
    pub(crate) p_next: *const c_void,
    pub(crate) use_min_q_index: vk::Bool32,
    pub(crate) min_q_index: QIndex,
    pub(crate) use_max_q_index: vk::Bool32,
    pub(crate) max_q_index: QIndex,
    pub(crate) use_max_frame_size: vk::Bool32,
    pub(crate) max_frame_size: FrameSize,
}

impl Default for RateControlLayerInfo {
    fn default() -> Self {
        Self {
            s_type: vk::StructureType::from_raw(RATE_CONTROL_LAYER_INFO),
            p_next: ptr::null(),
            use_min_q_index: vk::FALSE,
            min_q_index: QIndex::default(),
            use_max_q_index: vk::FALSE,
            max_q_index: QIndex::default(),
            use_max_frame_size: vk::FALSE,
            max_frame_size: FrameSize::default(),
        }
    }
}

// The sizes and offsets the registry's C declarations have on 64-bit targets, so a member
// missing, misplaced or of the wrong width fails the build.
#[cfg(target_pointer_width = "64")]
const _: () = {
    use std::mem::offset_of;
    assert!(size_of::<Features>() == 24);
    assert!(size_of::<Capabilities>() == 128);
    assert!(offset_of!(Capabilities, superblock_sizes) == 56);
    assert!(offset_of!(Capabilities, min_q_index) == 108);
    assert!(offset_of!(Capabilities, std_syntax_flags) == 124);
    assert!(size_of::<ProfileInfo>() == 24);
    assert!(size_of::<SessionCreateInfo>() == 24);
    assert!(size_of::<StdOperatingPointInfo>() == 20);
    assert!(offset_of!(StdOperatingPointInfo, decoder_buffer_delay) == 8);
    assert!(offset_of!(StdOperatingPointInfo, initial_display_delay_minus_1) == 16);
    assert!(size_of::<SessionParametersCreateInfo>() == 48);
    assert!(offset_of!(SessionParametersCreateInfo, std_operating_point_count) == 32);
    assert!(size_of::<StdPictureInfo>() == 152);
    assert!(offset_of!(StdPictureInfo, render_width_minus_1) == 20);
    assert!(offset_of!(StdPictureInfo, interpolation_filter) == 24);
    assert!(offset_of!(StdPictureInfo, ref_order_hint) == 34);
    assert!(offset_of!(StdPictureInfo, ref_frame_idx) == 42);
    assert!(offset_of!(StdPictureInfo, delta_frame_id_minus_1) == 52);
    assert!(offset_of!(StdPictureInfo, p_tile_info) == 80);
    assert!(offset_of!(StdPictureInfo, p_buffer_removal_times) == 144);
    assert!(size_of::<StdReferenceInfo>() == 24);
    assert!(offset_of!(StdReferenceInfo, p_extension_header) == 16);
    assert!(size_of::<PictureInfo>() == 80);
    assert!(offset_of!(PictureInfo, p_std_picture_info) == 32);
    assert!(offset_of!(PictureInfo, reference_name_slot_indices) == 40);
    assert!(offset_of!(PictureInfo, generate_obu_extension_header) == 72);
    assert!(size_of::<DpbSlotInfo>() == 24);
    assert!(size_of::<GopRemainingFrameInfo>() == 32);
    assert!(size_of::<RateControlInfo>() == 40);
    assert!(size_of::<RateControlLayerInfo>() == 64);
    assert!(offset_of!(RateControlLayerInfo, max_q_index) == 36);
    assert!(offset_of!(RateControlLayerInfo, max_frame_size) == 52);
};

#[cfg(test)]
mod tests;
