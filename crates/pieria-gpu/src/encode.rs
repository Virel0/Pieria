//! Encoding video on a GPU, as plain values: the [`Settings`] a caller asks for, the [`Codec`],
//! what a device's driver answered about its encoder ([`EncoderCaps`], and for H.265
//! [`H265Caps`]), and the [`Plan`] that joins them, or the reason they don't fit. Nothing here calls Vulkan, so all of it is tested and fuzzed
//! without a GPU; the driver's answers are untrusted input like any file's.
//!
//! Video is encoded a segment at a time (`docs/decisions/gpu-encode-segments.md`): each segment
//! is a closed group of pictures, an IDR picture then P pictures that each refer to the one
//! before, so a segment decodes without any other and can be made again on its own.

mod annex_b;
mod error;
mod h264;
pub mod h265;
mod nv12;

pub use annex_b::{
    ParameterSets, Segment, check_h265_picture, check_picture, h265_parameter_sets, parameter_sets,
};
pub use error::EncodeError;
pub use h264::{LEVELS, Level, Picture, level, log2_at_least, picture};
pub use h265::H265Caps;
pub use nv12::{pad_nv12, pad_p010};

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
}

impl Codec {
    /// Its name in a summary: `h264` or `h265`.
    pub fn name(self) -> &'static str {
        match self {
            Self::H264 => "h264",
            Self::Hevc | Self::Hevc10 => "h265",
        }
    }

    /// Whether pictures are P010 (10 bits in 16) rather than NV12.
    pub fn ten_bit(self) -> bool {
        self == Self::Hevc10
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
}

/// The largest granularity or alignment taken from a driver; answers above it are refused
/// rather than trusted to size buffers and pictures.
const MAX_GRANULARITY: u32 = 64;
const MAX_ALIGNMENT: u64 = 1 << 20;

/// The most bytes an H.264 macroblock takes, 4:2:0 at 8 bits (3,200 bits, H.264 clause A.3.1),
/// rounded up to leave room for slice headers.
const MAX_MACROBLOCK_BYTES: u64 = 400;
/// Room for a picture's headers and SEI beyond its macroblocks.
const PICTURE_HEADROOM: u64 = 64 * 1024;

/// The widest and tallest picture H.264 allows, in samples: 1,055 macroblocks, the square root
/// of eight times level 6.2's largest frame (clause A.3.1). It also keeps the arithmetic on
/// sizes far from overflowing.
const MAX_SIZE: u32 = 1_055 * 16;

/// Plans `settings` in H.264 for a device whose encoder answered `caps`, or says why it can't
/// take them.
pub fn plan(settings: &Settings, caps: &EncoderCaps) -> Result<Plan, EncodeError> {
    plan_for(Codec::H264, settings, caps, &H265Caps::default())
}

/// Plans `settings` in `codec` for a device whose encoder answered `caps` (and for H.265
/// `h265`), or says why it can't take them.
pub fn plan_for(
    codec: Codec,
    settings: &Settings,
    caps: &EncoderCaps,
    h265: &H265Caps,
) -> Result<Plan, EncodeError> {
    check_settings(settings)?;
    let unit = |axis: usize| {
        let picture = caps.picture_granularity.get(axis).copied().unwrap_or(1);
        let input = caps.input_granularity.get(axis).copied().unwrap_or(1);
        granularity(picture.max(input))
    };
    let (unit_w, unit_h) = (unit(0)?, unit(1)?);
    let coded_extent = [
        settings.width.next_multiple_of(unit_w),
        settings.height.next_multiple_of(unit_h),
    ];
    let fits = |axis: usize| {
        let size = coded_extent.get(axis).copied().unwrap_or(0);
        let min = caps.min_extent.get(axis).copied().unwrap_or(u32::MAX);
        let max = caps.max_extent.get(axis).copied().unwrap_or(0);
        (min..=max).contains(&size)
    };
    if !fits(0) || !fits(1) {
        return Err(unsupported(format!(
            "a {}x{} picture is outside the device's sizes, {}x{} to {}x{}",
            coded_extent[0],
            coded_extent[1],
            caps.min_extent[0],
            caps.min_extent[1],
            caps.max_extent[0],
            caps.max_extent[1]
        )));
    }
    if caps.max_dpb_slots < 2 || caps.max_active_references < 1 || caps.max_p_references < 1 {
        return Err(unsupported(
            "the device can't keep a reference picture for P pictures".to_owned(),
        ));
    }
    if caps.feedback_flags & FEEDBACK_NEEDED != FEEDBACK_NEEDED {
        return Err(unsupported(
            "the device doesn't say where each picture's bitstream is".to_owned(),
        ));
    }
    let max_bitrate = rate_control(settings, caps)?;
    let alignment =
        alignment(caps.bitstream_size_alignment)?.max(alignment(caps.bitstream_offset_alignment)?);
    let gop = u64::from(settings.gop);
    let (level, bytes, log2_max_poc_lsb, tools) = if codec.is_hevc() {
        let level = h265::level(
            coded_extent,
            settings.frame_rate,
            max_bitrate,
            caps.max_level,
        )?;
        let raw = Codec::Hevc.picture_bytes(coded_extent[0], coded_extent[1]);
        let tools = h265::tools(h265)?;
        (
            level,
            2 * raw + PICTURE_HEADROOM,
            h264::log2_at_least(gop),
            Some(tools),
        )
    } else {
        let macroblocks = u64::from(coded_extent[0] / 16) * u64::from(coded_extent[1] / 16);
        let level = h264::level(
            coded_extent,
            settings.frame_rate,
            max_bitrate,
            caps.max_level,
        )?;
        let bytes = macroblocks * MAX_MACROBLOCK_BYTES + PICTURE_HEADROOM;
        (level, bytes, h264::log2_at_least(2 * gop), None)
    };
    Ok(Plan {
        codec,
        settings: *settings,
        coded_extent,
        level,
        max_bitrate,
        log2_max_frame_num: h264::log2_at_least(gop),
        log2_max_poc_lsb,
        bitstream_capacity: bytes.next_multiple_of(alignment),
        h265: tools,
    })
}

/// Refuses settings no encoder could take.
fn check_settings(s: &Settings) -> Result<(), EncodeError> {
    let size = |v: u32| v != 0 && v.is_multiple_of(2) && v <= MAX_SIZE;
    if !size(s.width) || !size(s.height) {
        return Err(EncodeError::Invalid(
            "the width and height must be even, and from 2 to 16,880",
        ));
    }
    let [num, den] = s.frame_rate;
    // The VUI's time_scale is twice the numerator and must fit 32 bits.
    if num == 0 || den == 0 || num > i32::MAX as u32 {
        return Err(EncodeError::Invalid(
            "the frame rate must be a positive fraction",
        ));
    }
    if s.gop == 0 {
        return Err(EncodeError::Invalid(
            "a segment must have at least one picture",
        ));
    }
    match s.rate_control {
        RateControl::ConstantQp(qp) if qp > 51 => Err(EncodeError::Invalid(
            "H.264's and H.265's QP run from 0 to 51",
        )),
        RateControl::Cbr(0) | RateControl::Vbr(0) => {
            Err(EncodeError::Invalid("the bitrate must be more than zero"))
        }
        _ => Ok(()),
    }
}

/// The peak bitrate for `settings`' rate control, or why the device can't do it.
fn rate_control(settings: &Settings, caps: &EncoderCaps) -> Result<u64, EncodeError> {
    let rc = settings.rate_control;
    if caps.rate_control_modes & rc.mode() == 0 {
        return Err(unsupported(format!(
            "the device doesn't offer {} rate control",
            rc.name()
        )));
    }
    if settings.quality_level >= caps.max_quality_levels {
        return Err(unsupported(format!(
            "quality level {} is past the device's {} levels",
            settings.quality_level, caps.max_quality_levels
        )));
    }
    match rc {
        RateControl::ConstantQp(qp) => {
            if (caps.min_qp..=caps.max_qp).contains(&i32::from(qp)) {
                Ok(0)
            } else {
                Err(unsupported(format!(
                    "QP {qp} is outside the device's {} to {}",
                    caps.min_qp, caps.max_qp
                )))
            }
        }
        RateControl::Cbr(bitrate) | RateControl::Vbr(bitrate) if bitrate > caps.max_bitrate => {
            Err(unsupported(format!(
                "{bitrate} bit/s is past the device's {} bit/s",
                caps.max_bitrate
            )))
        }
        RateControl::Cbr(bitrate) => Ok(bitrate),
        RateControl::Vbr(bitrate) => Ok(bitrate.saturating_mul(2).min(caps.max_bitrate)),
    }
}

/// A driver's granularity as a size to round up to: at least a macroblock, a power of two no
/// larger than [`MAX_GRANULARITY`], so the largest of several is a multiple of each.
fn granularity(value: u32) -> Result<u32, EncodeError> {
    let value = value.max(16);
    if value > MAX_GRANULARITY || !value.is_power_of_two() {
        return Err(unsupported(format!(
            "the device's picture granularity of {value} isn't one Pieria takes"
        )));
    }
    Ok(value)
}

/// A driver's bitstream alignment, refused unless a power of two no larger than
/// [`MAX_ALIGNMENT`].
fn alignment(value: u64) -> Result<u64, EncodeError> {
    let value = value.max(1);
    if value > MAX_ALIGNMENT || !value.is_power_of_two() {
        return Err(unsupported(format!(
            "the device's bitstream alignment of {value} isn't one Pieria takes"
        )));
    }
    Ok(value)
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
