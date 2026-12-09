//! Decoding H.264 through Vulkan Video: whether a device decodes a stream's format, and the
//! stream's parameter sets as the driver takes them.

mod parameter_sets;
mod probe;

use ash::vk;

/// The H.264 decode profile of a stream: its `profile_idc` and whether its frames may hold
/// fields (decoded with interleaved lines). The same chain of structures is given to every call
/// that names the profile, as Vulkan requires.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Profile {
    idc: u32,
    interlaced: bool,
}

impl Profile {
    /// Calls `f` with the profile and a list holding it, valid during the call.
    fn with<R>(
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
        let info = vk::VideoProfileInfoKHR {
            p_next: std::ptr::from_ref(&h264).cast(),
            video_codec_operation: vk::VideoCodecOperationFlagsKHR::DECODE_H264,
            chroma_subsampling: vk::VideoChromaSubsamplingFlagsKHR::TYPE_420,
            luma_bit_depth: vk::VideoComponentBitDepthFlagsKHR::TYPE_8,
            chroma_bit_depth: vk::VideoComponentBitDepthFlagsKHR::TYPE_8,
            ..Default::default()
        };
        let list = vk::VideoProfileListInfoKHR::default().profiles(std::slice::from_ref(&info));
        f(&info, &list)
    }

    /// The profile in words, for a refusal.
    fn describe(self) -> String {
        let name = match self.idc {
            66 => "Baseline",
            77 => "Main",
            _ => "High",
        };
        let layout = if self.interlaced { " interlaced" } else { "" };
        format!("H.264 {name}{layout} 4:2:0 8-bit")
    }
}

/// The picture format decoded into and kept as references: NV12's layout.
const NV12: vk::Format = vk::Format::G8_B8R8_2PLANE_420_UNORM;

/// Device extensions a decoder needs.
const EXTENSIONS: [&std::ffi::CStr; 3] = [
    c"VK_KHR_video_queue",
    c"VK_KHR_video_decode_queue",
    c"VK_KHR_video_decode_h264",
];
