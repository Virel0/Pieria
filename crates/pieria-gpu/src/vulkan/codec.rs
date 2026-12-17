// The structure type values and the layouts of `VkVideoDecodeVP9ProfileInfoKHR`,
// `VkVideoEncodeAV1ProfileInfoKHR`, `VkVideoDecodeVP9CapabilitiesKHR` and
// `VkVideoEncodeAV1CapabilitiesKHR` below are translated by hand from the Khronos registry's
// `vulkan_core.h`. The header's notice:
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

//! The codec-specific structures each video profile query chains: ash's for the codecs in its
//! Vulkan 1.3.281 headers, and Pieria's own, from the Khronos registry, for VP9 decoding and AV1
//! encoding, which came later (`docs/decisions/vulkan-bindings.md`).

use std::ffi::c_void;
use std::ptr;

use ash::vk;

use crate::driver::{Codec, ProfileQuery};

/// `VK_STRUCTURE_TYPE_VIDEO_DECODE_VP9_PROFILE_INFO_KHR`.
const VP9_DECODE_PROFILE: vk::StructureType = vk::StructureType::from_raw(1_000_514_003);
/// `VK_STRUCTURE_TYPE_VIDEO_DECODE_VP9_CAPABILITIES_KHR`.
const VP9_DECODE_CAPABILITIES: vk::StructureType = vk::StructureType::from_raw(1_000_514_001);
/// `VK_STRUCTURE_TYPE_VIDEO_ENCODE_AV1_PROFILE_INFO_KHR`.
const AV1_ENCODE_PROFILE: vk::StructureType = vk::StructureType::from_raw(1_000_513_005);
/// `VK_STRUCTURE_TYPE_VIDEO_ENCODE_AV1_CAPABILITIES_KHR`.
const AV1_ENCODE_CAPABILITIES: vk::StructureType = vk::StructureType::from_raw(1_000_513_000);

/// `VkVideoDecodeVP9ProfileInfoKHR` and `VkVideoEncodeAV1ProfileInfoKHR`, which share a layout:
/// the codec's profile number after the header.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct StdProfileInfo {
    s_type: vk::StructureType,
    p_next: *const c_void,
    std_profile: u32,
}

/// `VkVideoDecodeVP9CapabilitiesKHR` (`N` = 1) and `VkVideoEncodeAV1CapabilitiesKHR` (`N` =
/// 28): the header, then members that are all 4 bytes wide (`uint32_t`, enums, `VkBool32` and
/// `VkExtent2D`'s two `uint32_t`), so they lie as an array of `N` would. Pieria reads none of
/// them, but the query must chain the structure, whole. AV1 encoding's 28 are `flags`,
/// `maxLevel`, four extents (`codedPictureAlignment`, `maxTiles`, `minTileSize`, `maxTileSize`),
/// `superblockSizes`, fourteen counts and masks from `maxSingleReferenceCount` to `maxQIndex`,
/// two `VkBool32` and `stdSyntaxFlags`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct OwnCapabilities<const N: usize> {
    s_type: vk::StructureType,
    p_next: *mut c_void,
    members: [u32; N],
}

impl<const N: usize> OwnCapabilities<N> {
    fn new(s_type: vk::StructureType) -> Self {
        Self {
            s_type,
            p_next: ptr::null_mut(),
            members: [0; N],
        }
    }
}

// The sizes the registry's C declarations have on 64-bit targets, so a wrong count shows here.
#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(size_of::<StdProfileInfo>() == 24);
    assert!(size_of::<OwnCapabilities<1>>() == 24);
    assert!(size_of::<OwnCapabilities<28>>() == 128);
};

/// The codec's profile structure for a query, to chain to `VkVideoProfileInfoKHR`.
pub(super) enum CodecProfile {
    DecodeH264(vk::VideoDecodeH264ProfileInfoKHR<'static>),
    DecodeH265(vk::VideoDecodeH265ProfileInfoKHR<'static>),
    DecodeAv1(vk::VideoDecodeAV1ProfileInfoKHR<'static>),
    EncodeH264(vk::VideoEncodeH264ProfileInfoKHR<'static>),
    EncodeH265(vk::VideoEncodeH265ProfileInfoKHR<'static>),
    Own(StdProfileInfo),
}

impl CodecProfile {
    /// Progressive pictures for H.264 decoding, and no film grain for AV1 decoding: the base
    /// every decoder of those codecs offers.
    pub(super) fn new(query: &ProfileQuery) -> Self {
        let p = query.profile;
        let own = |s_type| {
            Self::Own(StdProfileInfo {
                s_type,
                p_next: ptr::null(),
                std_profile: p,
            })
        };
        match query.operation {
            Codec::DecodeH264 => Self::DecodeH264(
                vk::VideoDecodeH264ProfileInfoKHR::default()
                    .std_profile_idc(p)
                    .picture_layout(vk::VideoDecodeH264PictureLayoutFlagsKHR::PROGRESSIVE),
            ),
            Codec::DecodeH265 => {
                Self::DecodeH265(vk::VideoDecodeH265ProfileInfoKHR::default().std_profile_idc(p))
            }
            Codec::DecodeAv1 => {
                Self::DecodeAv1(vk::VideoDecodeAV1ProfileInfoKHR::default().std_profile(p))
            }
            Codec::DecodeVp9 => own(VP9_DECODE_PROFILE),
            Codec::EncodeH264 => {
                Self::EncodeH264(vk::VideoEncodeH264ProfileInfoKHR::default().std_profile_idc(p))
            }
            Codec::EncodeH265 => {
                Self::EncodeH265(vk::VideoEncodeH265ProfileInfoKHR::default().std_profile_idc(p))
            }
            Codec::EncodeAv1 => own(AV1_ENCODE_PROFILE),
        }
    }

    /// The structure, for a `pNext` pointer; valid while `self` stays where it is.
    pub(super) fn as_next(&self) -> *const c_void {
        match self {
            Self::DecodeH264(s) => ptr::from_ref(s).cast(),
            Self::DecodeH265(s) => ptr::from_ref(s).cast(),
            Self::DecodeAv1(s) => ptr::from_ref(s).cast(),
            Self::EncodeH264(s) => ptr::from_ref(s).cast(),
            Self::EncodeH265(s) => ptr::from_ref(s).cast(),
            Self::Own(s) => ptr::from_ref(s).cast(),
        }
    }
}

/// The codec's capabilities structure for a query, to chain to the decode or encode one.
pub(super) enum CodecCapabilities {
    DecodeH264(vk::VideoDecodeH264CapabilitiesKHR<'static>),
    DecodeH265(vk::VideoDecodeH265CapabilitiesKHR<'static>),
    DecodeAv1(vk::VideoDecodeAV1CapabilitiesKHR<'static>),
    DecodeVp9(OwnCapabilities<1>),
    EncodeH264(vk::VideoEncodeH264CapabilitiesKHR<'static>),
    EncodeH265(vk::VideoEncodeH265CapabilitiesKHR<'static>),
    EncodeAv1(OwnCapabilities<28>),
}

impl CodecCapabilities {
    pub(super) fn new(codec: Codec) -> Self {
        match codec {
            Codec::DecodeH264 => Self::DecodeH264(Default::default()),
            Codec::DecodeH265 => Self::DecodeH265(Default::default()),
            Codec::DecodeAv1 => Self::DecodeAv1(Default::default()),
            Codec::DecodeVp9 => Self::DecodeVp9(OwnCapabilities::new(VP9_DECODE_CAPABILITIES)),
            Codec::EncodeH264 => Self::EncodeH264(Default::default()),
            Codec::EncodeH265 => Self::EncodeH265(Default::default()),
            Codec::EncodeAv1 => Self::EncodeAv1(OwnCapabilities::new(AV1_ENCODE_CAPABILITIES)),
        }
    }

    /// The structure, for a `pNext` pointer the driver writes through; valid while `self` stays
    /// where it is and isn't otherwise used.
    pub(super) fn as_next(&mut self) -> *mut c_void {
        match self {
            Self::DecodeH264(s) => ptr::from_mut(s).cast(),
            Self::DecodeH265(s) => ptr::from_mut(s).cast(),
            Self::DecodeAv1(s) => ptr::from_mut(s).cast(),
            Self::DecodeVp9(s) => ptr::from_mut(s).cast(),
            Self::EncodeH264(s) => ptr::from_mut(s).cast(),
            Self::EncodeH265(s) => ptr::from_mut(s).cast(),
            Self::EncodeAv1(s) => ptr::from_mut(s).cast(),
        }
    }
}
