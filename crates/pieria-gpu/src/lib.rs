//! The GPUs Pieria can use: [`capabilities`] asks the system's Vulkan loader for each device and
//! the video codec operations its driver offers (profiles, picture sizes, reference pictures,
//! picture formats, and an encoder's rate control), without creating a device or doing any work
//! on a GPU.
//!
//! The Vulkan library is loaded when [`capabilities`] runs, not linked, so Pieria runs on a
//! machine without one and says so ([`Status::NoLibrary`]). Everything a driver answers is
//! treated as untrusted input: counts are bounded by [`Limits`] before anything is allocated,
//! and any value gets a name or its number, never a panic. The calls into Vulkan are kept in one
//! module behind the safe [`Driver`] questions, which tests and fuzzing answer with made-up
//! values.
//!
//! [`decode`] is the front end of decoding H.264 on a GPU: it takes a stream a NAL unit at a
//! time and says what a GPU decoder does with each picture.
//!
//! [`Gpu::h264_encoder`] opens an H.264 encoder on a device through Vulkan Video, which encodes
//! a segment at a time ([`H264Encoder::encode_segment`]); [`encode`] holds its settings, the
//! plan made from a driver's answers, and the checks on what the driver writes.

#![deny(unsafe_code)]

pub mod decode;
mod driver;
pub mod encode;
mod names;
mod query;
mod report;
#[allow(unsafe_code)]
mod vulkan;

use pieria_core::Limits;

pub use driver::{
    BIT_DEPTHS, CHROMA, CapsAnswer, Codec, DeviceAnswer, Driver, DriverAnswer, EncodeAnswer,
    Failure, Formats, ProfileQuery, Usage,
};
pub use query::report;
pub use report::{Capabilities, Device, DriverInfo, Encode, Operation, Profile, SCHEMA, Status};

use encode::{EncodeError, ParameterSets, Plan, SegmentStats, Settings};

/// Asks the system's Vulkan loader for every device and its video codec operations, within
/// `limits`.
pub fn capabilities(limits: &Limits) -> Capabilities {
    let answer = |vulkan, detail: Option<String>, loader: Option<u32>| Capabilities {
        schema: SCHEMA,
        vulkan,
        detail,
        loader_version: loader.map(names::api_version),
        devices: Vec::new(),
    };
    match vulkan::open(limits) {
        vulkan::Opened::NoLibrary => answer(Status::NoLibrary, None, None),
        vulkan::Opened::LoaderTooOld => answer(Status::LoaderTooOld, None, None),
        vulkan::Opened::NoDriver(loader, code) => {
            answer(Status::NoDriver, Some(names::result(code)), loader)
        }
        vulkan::Opened::Failed(loader, e) => {
            answer(Status::Failed, Some(e.to_string()), Some(loader))
        }
        vulkan::Opened::Ready(vulkan) => {
            let devices = report(&*vulkan);
            let status = if devices.is_empty() {
                Status::NoDevices
            } else {
                Status::Available
            };
            let detail = vulkan.devices_cut().then(|| {
                format!(
                    "more than {} devices; the rest were left out",
                    vulkan::MAX_DEVICES
                )
            });
            Capabilities {
                devices,
                ..answer(status, detail, Some(vulkan.loader_version()))
            }
        }
    }
}

/// The system's Vulkan instance, opened to do work on a GPU.
pub struct Gpu(Box<vulkan::Vulkan>);

impl Gpu {
    /// Loads the system's Vulkan library and lists its devices, within `limits`.
    pub fn open(limits: &Limits) -> Result<Self, EncodeError> {
        match vulkan::open(limits) {
            vulkan::Opened::Ready(vulkan) if vulkan.device_count() > 0 => Ok(Self(vulkan)),
            vulkan::Opened::Ready(_) => Err(EncodeError::NoVulkan(Status::NoDevices)),
            vulkan::Opened::NoLibrary => Err(EncodeError::NoVulkan(Status::NoLibrary)),
            vulkan::Opened::LoaderTooOld => Err(EncodeError::NoVulkan(Status::LoaderTooOld)),
            vulkan::Opened::NoDriver(..) => Err(EncodeError::NoVulkan(Status::NoDriver)),
            vulkan::Opened::Failed(..) => Err(EncodeError::NoVulkan(Status::Failed)),
        }
    }

    /// Opens an H.264 encoder for `settings` on the device numbered `device` (in the order
    /// `pieria gpu` lists them), or on the first device that takes them.
    pub fn h264_encoder(
        &self,
        device: Option<usize>,
        settings: &Settings,
    ) -> Result<H264Encoder<'_>, EncodeError> {
        vulkan::encoder::open(&self.0, device, settings).map(H264Encoder)
    }
}

/// An H.264 encoder on one GPU, encoding a segment at a time: each segment starts with the
/// parameter sets and an IDR picture, and no picture refers outside its segment.
pub struct H264Encoder<'a>(vulkan::encoder::Encoder<'a>);

impl H264Encoder<'_> {
    /// The device's name.
    pub fn device_name(&self) -> &str {
        self.0.name()
    }

    /// The plan the encoder carries out.
    pub fn plan(&self) -> &Plan {
        self.0.plan()
    }

    /// The driver's tuning mode: `high-quality` where it took that one, else `default`.
    pub fn tuning(&self) -> &'static str {
        self.0.profile().tuning()
    }

    /// The parameter sets every segment starts with, as the driver wrote them, and whether it
    /// changed any field Pieria gave it.
    pub fn parameter_sets(&self) -> (Option<&ParameterSets>, bool) {
        self.0.parameter_sets()
    }

    /// Encodes one segment of up to the planned number of pictures, each read by `next`, which
    /// fills an NV12 picture of the planned size (the luma plane, then Cb and Cr interleaved at
    /// half size) and says whether it did; it says no at the end of the input. The segment is
    /// written to `out` as an H.264 Annex B byte stream. After a failure the encoder refuses
    /// further segments.
    pub fn encode_segment(
        &mut self,
        next: &mut dyn FnMut(&mut [u8]) -> std::io::Result<bool>,
        out: &mut dyn std::io::Write,
    ) -> Result<SegmentStats, EncodeError> {
        self.0.encode_segment(next, out)
    }
}
