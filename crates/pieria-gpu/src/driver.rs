//! The questions Pieria asks a Vulkan driver, and its answers as plain values.
//!
//! [`Driver`] is answered by the system's Vulkan loader and, in tests and fuzzing, by made-up
//! answers. Everything in an answer came from a driver, so it's treated as untrusted: the code
//! that turns answers into a [`Capabilities`](crate::Capabilities) report assumes nothing about
//! the values.

use std::fmt;

/// The questions [`report`](crate::report) asks about each device. Devices are numbered from 0
/// in the loader's order.
pub trait Driver {
    /// How many devices there are.
    fn device_count(&self) -> usize;
    /// The device's names for the Vulkan extensions it offers.
    fn extensions(&self, device: usize) -> &[String];
    /// What went wrong listing the device, for its report.
    fn problems(&self, device: usize) -> &[String];
    /// The device's description of itself.
    fn properties(&self, device: usize) -> DeviceAnswer;
    /// The video codec operations any of the device's queue families offers, as Vulkan's
    /// `VkVideoCodecOperationFlagsKHR`; none where the device lacks `VK_KHR_video_queue`.
    fn video_operations(&self, device: usize) -> Result<u32, Failure>;
    /// What the device can do for `profile`, or `None` where it doesn't run that profile.
    fn video_capabilities(
        &self,
        device: usize,
        profile: &ProfileQuery,
    ) -> Result<Option<CapsAnswer>, Failure>;
    /// The formats of pictures in `usage` for `profile`, as `VkFormat` values.
    fn video_formats(
        &self,
        device: usize,
        profile: &ProfileQuery,
        usage: Usage,
    ) -> Result<Formats, Failure>;
}

/// The formats a driver offers for a profile and usage.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Formats {
    /// `VkFormat` values, in the driver's order; a format may come more than once.
    pub formats: Vec<i32>,
    /// Whether the driver had more than Pieria read.
    pub cut: bool,
}

/// Why a question couldn't be answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The answer would go past Pieria's limits.
    Limit(pieria_core::Error),
    /// The call returned this `VkResult` error.
    Vulkan(i32),
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Limit(_) => f.write_str("a driver's answer goes past Pieria's limits"),
            Self::Vulkan(code) => f.write_str(&crate::names::result(*code)),
        }
    }
}

impl From<pieria_core::Error> for Failure {
    fn from(e: pieria_core::Error) -> Self {
        Self::Limit(e)
    }
}

/// A device's description of itself.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DeviceAnswer {
    /// `deviceName`.
    pub name: String,
    /// `vendorID`.
    pub vendor_id: u32,
    /// `deviceID`.
    pub device_id: u32,
    /// `deviceType`.
    pub kind: i32,
    /// `apiVersion`.
    pub api_version: u32,
    /// `driverVersion`.
    pub driver_version: u32,
    /// `VkPhysicalDeviceDriverProperties`, where the device offers it.
    pub driver: Option<DriverAnswer>,
    /// `VkPhysicalDevicePCIBusInfoPropertiesEXT`: domain, bus, device and function.
    pub pci: Option<[u32; 4]>,
}

/// `VkPhysicalDeviceDriverProperties`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DriverAnswer {
    /// `driverID`.
    pub id: i32,
    /// `driverName`.
    pub name: String,
    /// `driverInfo`.
    pub info: String,
}

/// What a device can do for one profile: `VkVideoCapabilitiesKHR` and the decode or encode
/// structure chained to it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CapsAnswer {
    /// `minCodedExtent`.
    pub min_extent: [u32; 2],
    /// `maxCodedExtent`.
    pub max_extent: [u32; 2],
    /// `maxDpbSlots`.
    pub max_dpb_slots: u32,
    /// `maxActiveReferencePictures`.
    pub max_active_references: u32,
    /// `VkVideoDecodeCapabilitiesKHR::flags`, for decoding.
    pub decode_flags: u32,
    /// `VkVideoEncodeCapabilitiesKHR`, for encoding.
    pub encode: Option<EncodeAnswer>,
}

/// `VkVideoEncodeCapabilitiesKHR`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EncodeAnswer {
    /// `rateControlModes`.
    pub rate_control_modes: u32,
    /// `maxQualityLevels`.
    pub max_quality_levels: u32,
    /// `maxBitrate`.
    pub max_bitrate: u64,
}

/// A video profile to ask about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProfileQuery {
    /// The codec operation.
    pub operation: Codec,
    /// The codec's profile number (`profile_idc` for H.264 and H.265, `seq_profile` for AV1,
    /// `profile` for VP9).
    pub profile: u32,
    /// `VkVideoChromaSubsamplingFlagBitsKHR`, one bit.
    pub chroma: u32,
    /// `VkVideoComponentBitDepthFlagBitsKHR`, one bit, for luma and chroma alike.
    pub bit_depth: u32,
}

/// Which pictures a format is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Usage {
    /// Pictures decoded into, or for encoding the pictures read from.
    Picture,
    /// Reference pictures.
    Dpb,
}

/// The video codec operations this build knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    /// H.264 decoding.
    DecodeH264,
    /// H.265 decoding.
    DecodeH265,
    /// AV1 decoding.
    DecodeAv1,
    /// VP9 decoding.
    DecodeVp9,
    /// H.264 encoding.
    EncodeH264,
    /// H.265 encoding.
    EncodeH265,
    /// AV1 encoding.
    EncodeAv1,
}

impl Codec {
    /// Every operation, in the report's order.
    pub const ALL: [Self; 7] = [
        Self::DecodeH264,
        Self::DecodeH265,
        Self::DecodeAv1,
        Self::DecodeVp9,
        Self::EncodeH264,
        Self::EncodeH265,
        Self::EncodeAv1,
    ];

    /// Its `VkVideoCodecOperationFlagBitsKHR` bit, the device extension that defines it, and its
    /// name in the report.
    fn about(self) -> (u32, &'static str, &'static str) {
        match self {
            Self::DecodeH264 => (0x1, "VK_KHR_video_decode_h264", "decode-h264"),
            Self::DecodeH265 => (0x2, "VK_KHR_video_decode_h265", "decode-h265"),
            Self::DecodeAv1 => (0x4, "VK_KHR_video_decode_av1", "decode-av1"),
            Self::DecodeVp9 => (0x8, "VK_KHR_video_decode_vp9", "decode-vp9"),
            Self::EncodeH264 => (0x1_0000, "VK_KHR_video_encode_h264", "encode-h264"),
            Self::EncodeH265 => (0x2_0000, "VK_KHR_video_encode_h265", "encode-h265"),
            Self::EncodeAv1 => (0x4_0000, "VK_KHR_video_encode_av1", "encode-av1"),
        }
    }

    /// Its `VkVideoCodecOperationFlagBitsKHR` bit.
    pub fn bit(self) -> u32 {
        self.about().0
    }

    /// The device extension that defines it.
    pub fn extension(self) -> &'static str {
        self.about().1
    }

    /// Its name in the report.
    pub fn name(self) -> &'static str {
        self.about().2
    }

    /// Whether it encodes.
    pub fn encodes(self) -> bool {
        self.bit() >= 0x1_0000
    }

    /// The codec's profiles Pieria asks about, with their names: the numbers are the codec
    /// specifications' own (H.264 and H.265 `profile_idc`, AV1 `seq_profile`, VP9 `profile`).
    pub fn profiles(self) -> &'static [(u32, &'static str)] {
        match self {
            Self::DecodeH264 | Self::EncodeH264 => &[
                (66, "baseline"),
                (77, "main"),
                (100, "high"),
                (244, "high-4:4:4-predictive"),
            ],
            Self::DecodeH265 | Self::EncodeH265 => &[
                (1, "main"),
                (2, "main-10"),
                (3, "main-still-picture"),
                (4, "range-extensions"),
                (9, "screen-content"),
            ],
            Self::DecodeAv1 | Self::EncodeAv1 => &[(0, "main"), (1, "high"), (2, "professional")],
            Self::DecodeVp9 => &[
                (0, "profile-0"),
                (1, "profile-1"),
                (2, "profile-2"),
                (3, "profile-3"),
            ],
        }
    }
}

/// `VkVideoChromaSubsamplingFlagBitsKHR` with the report's names.
pub const CHROMA: [(u32, &str); 4] = [
    (0x2, "4:2:0"),
    (0x4, "4:2:2"),
    (0x8, "4:4:4"),
    (0x1, "monochrome"),
];

/// `VkVideoComponentBitDepthFlagBitsKHR` with the bits they stand for.
pub const BIT_DEPTHS: [(u32, u8); 3] = [(0x1, 8), (0x4, 10), (0x10, 12)];
