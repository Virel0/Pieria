//! The codecs Pieria encodes through NVENC, and what each asks of the pictures and the driver.

use pieria_core::Limits;

use crate::ffi::{self, Guid};
use crate::{Error, Settings};

/// A codec, profile and bit depth NVENC encodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

/// The largest picture side NVENC encodes in H.264.
const MAX_H264_SIDE: u32 = 4096;
/// The largest picture side NVENC encodes in H.265 and AV1.
const MAX_SIDE: u32 = 8192;
/// Room for a picture's headers and SEI or metadata beyond its samples.
const PICTURE_HEADROOM: u64 = 64 * 1024;

impl Codec {
    /// The codec's name in a summary: `h264`, `h265` or `av1`.
    pub fn name(self) -> &'static str {
        match self {
            Self::H264 => "h264",
            Self::Hevc | Self::Hevc10 => "h265",
            Self::Av1 | Self::Av1_10 => "av1",
        }
    }

    /// The profile's name in a summary: `high`, `main` or `main10`.
    pub fn profile(self) -> &'static str {
        match self {
            Self::H264 => "high",
            Self::Hevc | Self::Av1 | Self::Av1_10 => "main",
            Self::Hevc10 => "main10",
        }
    }

    /// Bits per sample: 8, or 10 for [`Codec::Hevc10`] and [`Codec::Av1_10`].
    pub fn bit_depth(self) -> u8 {
        if self.ten_bit() { 10 } else { 8 }
    }

    /// Whether pictures are P010 (10 bits in 16) rather than NV12.
    pub fn ten_bit(self) -> bool {
        matches!(self, Self::Hevc10 | Self::Av1_10)
    }

    /// Whether this is AV1, whose stream is OBUs rather than Annex B NAL units.
    pub fn is_av1(self) -> bool {
        matches!(self, Self::Av1 | Self::Av1_10)
    }

    /// The highest constant QP: 51 for H.264 and H.265, 255 (AV1's `base_q_idx`) for AV1.
    pub fn max_qp(self) -> u8 {
        if self.is_av1() { 255 } else { 51 }
    }

    /// The largest width or height NVENC encodes in this codec.
    pub fn max_side(self) -> u32 {
        if self == Self::H264 {
            MAX_H264_SIDE
        } else {
            MAX_SIDE
        }
    }

    /// The bytes of one picture of `settings`' size: NV12 (the luma plane, then the chroma plane
    /// at half height), or P010 (the same, two bytes a sample) for 10-bit codecs.
    pub fn frame_bytes(self, settings: &Settings) -> u64 {
        settings.frame_bytes() * if self.ten_bit() { 2 } else { 1 }
    }

    /// The most bytes one encoded picture may take; the driver claiming more is refused. For
    /// H.264, the most a macroblock may take (`Settings::max_picture_bytes`); H.265 and AV1 set
    /// no such bound per block, so twice the 8-bit picture's own size, beyond what either
    /// codec's levels allow at any compression they set, and room for headers.
    pub fn max_picture_bytes(self, settings: &Settings, limits: &Limits) -> Result<usize, Error> {
        if self == Self::H264 {
            return settings.max_picture_bytes(limits);
        }
        let bytes = 2 * settings.frame_bytes() + PICTURE_HEADROOM;
        Ok(limits.allocation(bytes, 0)?)
    }

    pub(crate) fn guid(self) -> Guid {
        match self {
            Self::H264 => ffi::CODEC_H264,
            Self::Hevc | Self::Hevc10 => ffi::CODEC_HEVC,
            Self::Av1 | Self::Av1_10 => ffi::CODEC_AV1,
        }
    }

    pub(crate) fn profile_guid(self) -> Guid {
        match self {
            Self::H264 => ffi::H264_PROFILE_HIGH,
            Self::Hevc => ffi::HEVC_PROFILE_MAIN,
            Self::Hevc10 => ffi::HEVC_PROFILE_MAIN10,
            Self::Av1 | Self::Av1_10 => ffi::AV1_PROFILE_MAIN,
        }
    }

    pub(crate) fn buffer_format(self) -> u32 {
        if self.ten_bit() {
            ffi::BUFFER_FORMAT_YUV420_10BIT
        } else {
            ffi::BUFFER_FORMAT_NV12
        }
    }

    /// The codec's name in the message saying a GPU's NVENC doesn't offer it.
    pub(crate) fn missing(self) -> &'static str {
        match self {
            Self::H264 => "this GPU's NVENC doesn't encode H.264",
            Self::Hevc | Self::Hevc10 => "this GPU's NVENC doesn't encode H.265",
            Self::Av1 | Self::Av1_10 => "this GPU's NVENC doesn't encode AV1",
        }
    }
}

/// Checks `settings`' size against what a GPU's NVENC answered it encodes in a codec: the
/// smallest and largest width, then height. A picture outside them is a setting it can't take;
/// an answer no GPU would give (none past zero, or a smallest past the largest) is refused.
pub(crate) fn check_sizes(settings: &Settings, answered: [i32; 4]) -> Result<(), Error> {
    let [min_w, max_w, min_h, max_h] = answered.map(|v| u32::try_from(v).unwrap_or(0));
    if min_w == 0 || min_h == 0 || min_w > max_w || min_h > max_h {
        return Err(Error::Driver("picture sizes no encoder could have"));
    }
    if !(min_w..=max_w).contains(&settings.width) || !(min_h..=max_h).contains(&settings.height) {
        return Err(Error::Settings(
            "a picture size outside what this GPU's NVENC encodes in the codec",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
