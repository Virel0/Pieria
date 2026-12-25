//! Encoding video on a GPU, as plain values: the [`Settings`] a caller asks for, the [`Codec`],
//! what a device's driver answered about its encoder ([`EncoderCaps`], and for H.265
//! [`H265Caps`]), and the [`Plan`] that joins them, or the reason they don't fit. Nothing here calls Vulkan, so all of it is tested and fuzzed
//! without a GPU; the driver's answers are untrusted input like any file's.
//!
//! Video is encoded a segment at a time (`docs/decisions/gpu-encode-segments.md`): each segment
//! is a closed group of pictures, an IDR picture then P pictures that each refer to the one
//! before, so a segment decodes without any other and can be made again on its own.

mod annex_b;
pub mod av1;
mod error;
mod h264;
pub mod h265;
mod nv12;
mod plan;

pub use annex_b::{
    ParameterSets, Segment, check_h265_picture, check_picture, h265_parameter_sets, parameter_sets,
};
pub use error::EncodeError;
pub use h264::{LEVELS, Level, Picture, level, log2_at_least, picture};
pub use h265::H265Caps;
pub use nv12::{pad_nv12, pad_p010};
pub use plan::{plan, plan_av1, plan_for};

/// A codec, profile and bit depth the Vulkan encoder encodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Codec {
    /// H.264 High profile, 8-bit, from NV12.
    H264,
    /// H.265 Main profile, 8-bit, from NV12.
    Hevc,
    /// H.265 Main 10 profile, 10-bit, from P010.
    Hevc10,
    /// AV1 Main profile, 8-bit, from NV12.
    Av1,
    /// AV1 Main profile, 10-bit, from P010.
    Av1_10,
}

impl Codec {
    /// Its name in a summary: `h264`, `h265` or `av1`.
    pub fn name(self) -> &'static str {
        match self {
            Self::H264 => "h264",
            Self::Hevc | Self::Hevc10 => "h265",
            Self::Av1 | Self::Av1_10 => "av1",
        }
    }

    /// Whether pictures are P010 (10 bits in 16) rather than NV12.
    pub fn ten_bit(self) -> bool {
        matches!(self, Self::Hevc10 | Self::Av1_10)
    }

    /// Whether it's AV1.
    pub fn is_av1(self) -> bool {
        av1::is_av1(self)
    }

    /// Whether it's H.265.
    pub fn is_hevc(self) -> bool {
        matches!(self, Self::Hevc | Self::Hevc10)
    }

    /// The bytes of one picture of `width` by `height`: NV12, or P010 at two bytes a sample.
    pub fn picture_bytes(self, width: u32, height: u32) -> u64 {
        let nv12 = u64::from(width) * u64::from(height) * 3 / 2;
        if self.ten_bit() { 2 * nv12 } else { nv12 }
    }
}

/// What the caller asks of an encoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    /// The width of the pictures, in luma samples; even, as 4:2:0 needs.
    pub width: u32,
    /// The height of the pictures, in luma samples; even.
    pub height: u32,
    /// Frames per second, as numerator and denominator.
    pub frame_rate: [u32; 2],
    /// How the encoder spends bits.
    pub rate_control: RateControl,
    /// The driver's quality level, from 0 (its default) to one less than the levels it offers;
    /// higher levels may give better pictures for the bits at some cost in speed.
    pub quality_level: u32,
    /// The pixels' shape, width to height, to write in the stream's headers (AV1's
    /// have no place for it); none for
    /// pixels that are square or of a shape nobody said.
    pub sample_aspect_ratio: Option<[u16; 2]>,
    /// Pictures per segment: each segment starts with an IDR picture.
    pub gop: u32,
}

/// How the encoder spends bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RateControl {
    /// Every picture at this quantisation parameter, the bits falling where they may.
    ConstantQp(u8),
    /// A constant bitrate, in bits per second.
    Cbr(u64),
    /// A variable bitrate averaging this many bits per second, peaking at twice that or the
    /// device's highest, whichever is lower.
    Vbr(u64),
}

impl RateControl {
    /// Its `VkVideoEncodeRateControlModeFlagBitsKHR` bit.
    pub fn mode(self) -> u32 {
        match self {
            Self::ConstantQp(_) => RATE_CONTROL_DISABLED,
            Self::Cbr(_) => RATE_CONTROL_CBR,
            Self::Vbr(_) => RATE_CONTROL_VBR,
        }
    }

    /// Its name in the summary: `constant-qp`, `cbr` or `vbr`.
    pub fn name(self) -> &'static str {
        match self {
            Self::ConstantQp(_) => "constant-qp",
            Self::Cbr(_) => "cbr",
            Self::Vbr(_) => "vbr",
        }
    }
}

/// `VK_VIDEO_ENCODE_RATE_CONTROL_MODE_DISABLED_BIT_KHR`: no rate control, a QP per picture.
pub const RATE_CONTROL_DISABLED: u32 = 0x1;
/// `VK_VIDEO_ENCODE_RATE_CONTROL_MODE_CBR_BIT_KHR`.
pub const RATE_CONTROL_CBR: u32 = 0x2;
/// `VK_VIDEO_ENCODE_RATE_CONTROL_MODE_VBR_BIT_KHR`.
pub const RATE_CONTROL_VBR: u32 = 0x4;
/// `VK_VIDEO_ENCODE_FEEDBACK_BITSTREAM_BUFFER_OFFSET_BIT_KHR` and `..._BYTES_WRITTEN_BIT_KHR`:
/// where each picture's bitstream starts and how long it is, which Pieria needs to read it.
pub const FEEDBACK_NEEDED: u32 = 0x1 | 0x2;

/// What a device's driver answered about H.264 encoding for High profile, 4:2:0, 8-bit:
/// `VkVideoCapabilitiesKHR`, `VkVideoEncodeCapabilitiesKHR` and
/// `VkVideoEncodeH264CapabilitiesKHR`, as plain values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EncoderCaps {
    /// `minCodedExtent`.
    pub min_extent: [u32; 2],
    /// `maxCodedExtent`.
    pub max_extent: [u32; 2],
    /// `pictureAccessGranularity`.
    pub picture_granularity: [u32; 2],
    /// `encodeInputPictureGranularity`.
    pub input_granularity: [u32; 2],
    /// `maxDpbSlots`.
    pub max_dpb_slots: u32,
    /// `maxActiveReferencePictures`.
    pub max_active_references: u32,
    /// `maxPPictureL0ReferenceCount`.
    pub max_p_references: u32,
    /// `minBitstreamBufferOffsetAlignment`.
    pub bitstream_offset_alignment: u64,
    /// `minBitstreamBufferSizeAlignment`.
    pub bitstream_size_alignment: u64,
    /// `rateControlModes`.
    pub rate_control_modes: u32,
    /// `maxQualityLevels`.
    pub max_quality_levels: u32,
    /// `maxBitrate`, in bits per second.
    pub max_bitrate: u64,
    /// `supportedEncodeFeedbackFlags`.
    pub feedback_flags: u32,
    /// `maxLevelIdc`, as the Vulkan video headers number levels: 0 for 1.0 up to 18 for 6.2.
    pub max_level: u32,
    /// `minQp`.
    pub min_qp: i32,
    /// `maxQp`.
    pub max_qp: i32,
}

/// How [`Settings`] are carried out on a device whose encoder answered with [`EncoderCaps`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    /// The codec planned for.
    pub codec: Codec,
    /// The settings planned for.
    pub settings: Settings,
    /// The size encoded: the picture rounded up to whole macroblocks and the device's
    /// granularity; the sequence parameter set crops it back to the picture.
    pub coded_extent: [u32; 2],
    /// The level the stream declares: the lowest the picture size, frame rate and bitrate fit.
    /// For H.265, `std` numbers it as `StdVideoH265LevelIdc` and `idc` is `general_level_idc`.
    pub level: Level,
    /// The peak bitrate for rate control, in bits per second; 0 for constant QP.
    pub max_bitrate: u64,
    /// `log2_max_frame_num_minus4 + 4`: enough that `frame_num` doesn't wrap in a segment
    /// shorter than 65,536 pictures.
    pub log2_max_frame_num: u8,
    /// `log2_max_pic_order_cnt_lsb_minus4 + 4`, chosen the same way for picture order counts.
    pub log2_max_poc_lsb: u8,
    /// The bytes kept for each picture's bitstream: more than the largest picture H.264 allows
    /// at this size (for H.265, twice the 8-bit picture's own size and room for headers),
    /// rounded up to the device's alignment.
    pub bitstream_capacity: u64,
    /// H.265's block sizes and tools; none for H.264.
    pub h265: Option<h265::Tools>,
    /// AV1's tools, and what the driver answered that each frame is checked against; none for
    /// H.264 and H.265.
    pub av1: Option<av1::Tools>,
}

impl Plan {
    /// The size each picture is coded at, as the encode is told it
    /// (`VkVideoPictureResourceInfoKHR::codedExtent`): [`Plan::coded_extent`] for H.264 and
    /// H.265, whose parameter sets crop it back, but the picture's own size for AV1, which codes
    /// any size and whose frame size is the coded size. Pictures and references are allocated at
    /// `coded_extent` either way, the samples past the picture filled from its edges.
    pub fn picture_extent(&self) -> [u32; 2] {
        if self.codec.is_av1() {
            [self.settings.width, self.settings.height]
        } else {
            self.coded_extent
        }
    }
}

fn unsupported(why: String) -> EncodeError {
    EncodeError::Unsupported(why)
}

/// What one segment came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SegmentStats {
    /// Pictures encoded.
    pub pictures: u32,
    /// Bytes written, parameter sets included.
    pub bytes: u64,
}

#[cfg(test)]
mod tests;
