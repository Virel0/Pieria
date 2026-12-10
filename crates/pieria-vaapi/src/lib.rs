//! Video on AMD and Intel GPUs through VA-API, beside Vulkan Video in `pieria-gpu`, for the GPUs
//! whose drivers don't offer Vulkan Video by default (`docs/decisions/gpu-vaapi.md`).
//!
//! [`capabilities`] loads libva at run time (`libva.so.2` and `libva-drm.so.2`), so Pieria runs
//! on machines without it and says so ([`Status::NoLibrary`]). It opens each DRM render node
//! (`/dev/dri/renderD128` and up), starts libva's driver on it, and lists the profiles the
//! driver offers, what it does with each (decoding, encoding, video processing), and for
//! decoding the picture formats and largest picture it takes. It creates no decoder and does no
//! work on a GPU.
//!
//! The calls into libva are in one module, `sys`, each `unsafe` block saying what makes it sound;
//! the structures they take are translated by hand from libva's headers in `ffi`, their layout
//! checked at build time. The report is built through the safe [`Driver`] questions, which tests
//! and fuzzing answer with made-up values, and everything a driver answers is bounded and
//! checked as a file would be.

#![deny(unsafe_code)]

mod av1;
mod decoder;
mod driver;
mod error;
#[allow(
    dead_code,
    reason = "the declarations mirror libva's: constants are there to name its values"
)]
mod ffi;
#[doc(hidden)]
pub mod fuzzing;
mod h264;
mod hevc;
mod names;
mod nodes;
mod open;
mod query;
mod readback;
mod report;
mod slices;
#[allow(unsafe_code)]
mod sys;

pub use driver::{Driver, Failure, InitAnswer, NodeAnswer};
pub use error::DecodeError;
pub use nodes::MAX_NODES;
pub use query::{MAX_ENTRYPOINTS, MAX_PROFILES, MAX_VENDOR, report};
pub use report::{Capabilities, Decode, Device, DeviceStatus, Profile, Status};

use pieria_core::Limits;
use pieria_gpu::decode::{Format, Frame, Stats};

/// libva, loaded, and the machine's render nodes: what decoders are opened from.
pub struct Vaapi {
    va: sys::Libva,
    nodes: Vec<nodes::Node>,
}

impl Vaapi {
    /// Loads libva and lists the render nodes, without starting any driver.
    pub fn open() -> Result<Self, DecodeError> {
        let va = sys::Libva::load().map_err(|_| DecodeError::NoLibrary)?;
        let (nodes, _) = nodes::list();
        Ok(Self { va, nodes })
    }

    /// How many render nodes there are; decoders number them from 0, in the order `pieria gpu`
    /// lists them.
    pub fn device_count(&self) -> usize {
        self.nodes.len()
    }

    /// An H.264 decoder that opens its session on the render node numbered `device`, or on the
    /// first whose driver decodes the stream, once the stream's first picture comes. `limits`
    /// bound each picture's slices, the parameter sets and the pictures read back.
    pub fn h264_decoder(&self, device: Option<usize>, limits: &Limits) -> H264Decoder<'_> {
        H264Decoder(decoder::Decoder::new(self, device, limits))
    }

    /// An H.265 decoder, as [`Vaapi::h264_decoder`] opens one for H.264: Main and Main 10
    /// streams, 4:2:0, handed on as NV12 or P010.
    pub fn hevc_decoder(&self, device: Option<usize>, limits: &Limits) -> HevcDecoder<'_> {
        HevcDecoder(decoder::Decoder::new(self, device, limits))
    }

    /// An AV1 decoder, as [`Vaapi::h264_decoder`] opens one for H.264: Main profile streams,
    /// 4:2:0, handed on as NV12 or P010. `limits` bound each temporal unit's OBUs and each
    /// frame's tiles.
    pub fn av1_decoder(&self, device: Option<usize>, limits: &Limits) -> Av1Decoder<'_> {
        Av1Decoder(decoder::Decoder::new(self, device, limits))
    }
}

/// An H.264 decoder on one render node: give it the stream's NAL units in order, and it hands on
/// each decoded picture as NV12, in output order. After a failure it refuses further work.
pub struct H264Decoder<'a>(decoder::Decoder<'a, pieria_gpu::decode::Stream>);

/// An H.265 decoder on one render node: give it the stream's NAL units in order, and it hands on
/// each decoded picture as NV12 (8-bit) or P010 (10-bit), in output order. After a failure it
/// refuses further work.
pub struct HevcDecoder<'a>(decoder::Decoder<'a, pieria_gpu::decode::hevc::Stream>);

/// An AV1 decoder on one render node: give it the stream's temporal units in order, and it hands
/// on each frame shown as NV12 (8-bit) or P010 (10-bit), as decoded, without film grain
/// ([`Stats::grain_left_out`] counts the frames that had some). After a failure it refuses further
/// work.
pub struct Av1Decoder<'a>(decoder::Decoder<'a, pieria_gpu::decode::av1::Stream>);

/// The methods the decoders share.
macro_rules! decoder_methods {
    ($decoder:ident, $push:literal) => {
        impl $decoder<'_> {
            /// The render node and its driver's description of itself, once the first picture
            /// opened a session.
            pub fn device_name(&self) -> Option<&str> {
                self.0.name()
            }

            /// The format the session was opened for, once it is.
            pub fn format(&self) -> Option<Format> {
                self.0.format()
            }

            /// What the stream held besides its pictures, so far.
            pub fn stats(&self) -> Stats {
                self.0.stats()
            }

            /// How long opening the session took (the driver, its config, context and
            /// surfaces), once the first picture opened it.
            pub fn setup_time(&self) -> std::time::Duration {
                self.0.setup_time()
            }

            #[doc = $push]
            pub fn push(
                &mut self,
                unit: &[u8],
                sink: &mut dyn FnMut(&Frame<'_>) -> std::io::Result<()>,
            ) -> Result<(), DecodeError> {
                self.0.push(unit, sink)
            }

            /// Ends the stream: decodes what's left and hands on every picture still waiting.
            pub fn finish(
                &mut self,
                sink: &mut dyn FnMut(&Frame<'_>) -> std::io::Result<()>,
            ) -> Result<(), DecodeError> {
                self.0.finish(sink)
            }
        }
    };
}

decoder_methods!(
    Av1Decoder,
    "Takes the next temporal unit, in the low overhead bitstream format, and hands the frames \
     it shows to `sink` as they're ready, in order."
);
decoder_methods!(
    HevcDecoder,
    "Takes the next NAL unit, whole with its header and without its start code, and hands \
     decoded pictures to `sink` as they're ready, in output order."
);
decoder_methods!(
    H264Decoder,
    "Takes the next NAL unit, whole with its header and without its start code, and hands \
     decoded pictures to `sink` as they're ready, in output order."
);

/// Loads libva and asks each render node's driver what it offers.
pub fn capabilities() -> Capabilities {
    let answer = |status, detail: Option<&str>| Capabilities {
        status,
        detail: detail.map(str::to_owned),
        devices: Vec::new(),
    };
    let va = match sys::Libva::load() {
        Ok(va) => va,
        Err(sys::LoadError::NoLibrary) => return answer(Status::NoLibrary, None),
        Err(sys::LoadError::Missing) => {
            return answer(
                Status::NoLibrary,
                Some("libva lacks a function Pieria calls"),
            );
        }
    };
    let (nodes, cut) = nodes::list();
    if nodes.is_empty() {
        return answer(Status::NoDevices, None);
    }
    let system = sys::System::open(&va, nodes);
    let devices = report(&system);
    let started = devices.iter().any(|d| d.status == DeviceStatus::Available);
    let detail = cut.then(|| format!("more than {MAX_NODES} render nodes; the rest were left out"));
    Capabilities {
        status: if started {
            Status::Available
        } else {
            Status::NoDriver
        },
        detail,
        devices,
    }
}
