//! The decode profile a session is opened for, and what follows from it: the picture format,
//! the device extensions and the codec operation.

use std::ffi::c_void;
use std::ptr;

use ash::vk;

use crate::decode::{Codec, Format};

/// The decode profile of a stream: its codec and profile, its bit depth, and for H.264 whether
/// its frames may hold fields (decoded with interleaved lines). The same chain of structures is
/// given to every call that names the profile, as Vulkan requires. AV1's profile never asks the
/// decoder to add film grain (docs/decisions/gpu-av1-decode.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Profile {
    codec: Codec,
    idc: u32,
    interlaced: bool,
    bit_depth: u8,
}

impl Profile {
    /// The profile `format` is decoded with.
    pub(super) fn of(format: &Format) -> Self {
        Self {
            codec: format.codec,
            idc: u32::from(format.profile_idc),
            interlaced: format.interlaced,
            bit_depth: format.bit_depth,
        }
    }

    /// The codec.
    pub(super) fn codec(self) -> Codec {
        self.codec
    }

    /// Calls `f` with the profile and a list holding it, valid during the call.
    pub(super) fn with<R>(
        self,
        f: impl FnOnce(&vk::VideoProfileInfoKHR<'_>, &vk::VideoProfileListInfoKHR<'_>) -> R,
    ) -> R {
        let h264 = vk::VideoDecodeH264ProfileInfoKHR {
            std_profile_idc: self.idc,
            picture_layout: if self.interlaced {
                vk::VideoDecodeH264PictureLayoutFlagsKHR::INTERLACED_INTERLEAVED_LINES
            } else {
                vk::VideoDecodeH264PictureLayoutFlagsKHR::PROGRESSIVE
            },
            ..Default::default()
        };
        let h265 = vk::VideoDecodeH265ProfileInfoKHR {
            std_profile_idc: self.idc,
            ..Default::default()
        };
        let av1 = vk::VideoDecodeAV1ProfileInfoKHR {
            std_profile: self.idc,
            film_grain_support: vk::FALSE,
            ..Default::default()
        };
        let vp9 = super::vp9::ffi::ProfileInfo::new(self.idc);
        let (codec, operation): (*const c_void, _) = match self.codec {
            Codec::H264 => (
                ptr::from_ref(&h264).cast(),
                vk::VideoCodecOperationFlagsKHR::DECODE_H264,
            ),
            Codec::H265 => (
                ptr::from_ref(&h265).cast(),
                vk::VideoCodecOperationFlagsKHR::DECODE_H265,
            ),
            Codec::Av1 => (
                ptr::from_ref(&av1).cast(),
                vk::VideoCodecOperationFlagsKHR::DECODE_AV1,
            ),
            Codec::Vp9 => (ptr::from_ref(&vp9).cast(), self.operation()),
            // Vulkan Video has neither: no device offers an empty operation.
            Codec::Vc1 | Codec::Mpeg2 | Codec::Mpeg4 | Codec::Vp8 => {
                (ptr::null(), vk::VideoCodecOperationFlagsKHR::empty())
            }
        };
        let depth = if self.bit_depth == 10 {
            vk::VideoComponentBitDepthFlagsKHR::TYPE_10
        } else {
            vk::VideoComponentBitDepthFlagsKHR::TYPE_8
        };
        let info = vk::VideoProfileInfoKHR {
            p_next: codec,
            video_codec_operation: operation,
            chroma_subsampling: vk::VideoChromaSubsamplingFlagsKHR::TYPE_420,
            luma_bit_depth: depth,
            chroma_bit_depth: depth,
            ..Default::default()
        };
        let list = vk::VideoProfileListInfoKHR::default().profiles(std::slice::from_ref(&info));
        f(&info, &list)
    }

    /// The profile in words, for a refusal.
    pub(super) fn describe(self) -> String {
        let name = match (self.codec, self.idc) {
            (Codec::H264, 66) => "H.264 Baseline",
            (Codec::H264, 77) => "H.264 Main",
            (Codec::H264, _) => "H.264 High",
            (Codec::H265, 1) => "H.265 Main",
            (Codec::H265, _) => "H.265 Main 10",
            (Codec::Av1, _) => "AV1 Main",
            (Codec::Vc1, _) => "VC-1",
            (Codec::Mpeg2, _) => "MPEG-2",
            (Codec::Mpeg4, _) => "MPEG-4 Part 2",
            (Codec::Vp8, _) => "VP8",
            (Codec::Vp9, 0) => "VP9 Profile 0",
            (Codec::Vp9, _) => "VP9 Profile 2",
        };
        let layout = if self.interlaced { " interlaced" } else { "" };
        format!("{name}{layout} 4:2:0 {}-bit", self.bit_depth)
    }

    /// The picture format decoded into and kept as references: NV12's layout at 8 bits, P010's
    /// at 10.
    pub(super) fn picture_format(self) -> vk::Format {
        if self.bit_depth == 10 { P010 } else { NV12 }
    }

    /// Bytes per sample in the pictures read out.
    pub(super) fn sample_bytes(self) -> u64 {
        if self.bit_depth > 8 { 2 } else { 1 }
    }

    /// The device extensions decoding the codec needs.
    pub(super) fn extensions(self) -> [&'static std::ffi::CStr; 3] {
        let codec = match self.codec {
            Codec::H264 => c"VK_KHR_video_decode_h264",
            Codec::H265 => c"VK_KHR_video_decode_h265",
            Codec::Av1 => c"VK_KHR_video_decode_av1",
            Codec::Vp9 => super::vp9::ffi::EXTENSION,
            // No extension decodes these: the decode queue's is asked for twice instead.
            Codec::Vc1 | Codec::Mpeg2 | Codec::Mpeg4 | Codec::Vp8 => c"VK_KHR_video_decode_queue",
        };
        [c"VK_KHR_video_queue", c"VK_KHR_video_decode_queue", codec]
    }

    /// The codec's decode operation, as queue families list them.
    pub(super) fn operation(self) -> vk::VideoCodecOperationFlagsKHR {
        match self.codec {
            Codec::H264 => vk::VideoCodecOperationFlagsKHR::DECODE_H264,
            Codec::H265 => vk::VideoCodecOperationFlagsKHR::DECODE_H265,
            Codec::Av1 => vk::VideoCodecOperationFlagsKHR::DECODE_AV1,
            Codec::Vp9 => vk::VideoCodecOperationFlagsKHR::from_raw(super::vp9::ffi::OPERATION),
            Codec::Vc1 | Codec::Mpeg2 | Codec::Mpeg4 | Codec::Vp8 => {
                vk::VideoCodecOperationFlagsKHR::empty()
            }
        }
    }
}

/// The picture format of 8-bit pictures: NV12's layout.
const NV12: vk::Format = vk::Format::G8_B8R8_2PLANE_420_UNORM;
/// The picture format of 10-bit pictures: P010's layout, each sample in the top ten bits of
/// two bytes.
const P010: vk::Format = vk::Format::G10X6_B10X6R10X6_2PLANE_420_UNORM_3PACK16;
