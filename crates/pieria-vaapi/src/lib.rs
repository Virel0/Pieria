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

mod decoder;
mod driver;
pub mod encode;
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
mod lent;
mod mpeg2;
mod names;
mod nodes;
mod open;
mod process;
mod query;
mod readback;
mod report;
mod slices;
mod slots;
#[allow(unsafe_code)]
mod sys;
mod unfinished;
mod vc1;
mod vp9;

pub use driver::{Driver, Failure, InitAnswer, NodeAnswer};
pub use error::DecodeError;
pub use lent::Picture;
pub use nodes::MAX_NODES;
pub use process::{HostProcessor, Process};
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

    /// A VC-1 decoder, as [`Vaapi::h264_decoder`] opens one for H.264: the Simple, Main and
    /// Advanced profiles, handed on as NV12.
    pub fn vc1_decoder(&self, device: Option<usize>, limits: &Limits) -> Vc1Decoder<'_> {
        Vc1Decoder(decoder::Decoder::new(self, device, limits))
    }

    /// An MPEG-2 decoder, as [`Vaapi::h264_decoder`] opens one for H.264: the Simple and Main
    /// profiles, 4:2:0, handed on as NV12, each frame once whatever its `repeat_first_field` says.
    pub fn mpeg2_decoder(&self, device: Option<usize>, limits: &Limits) -> Mpeg2Decoder<'_> {
        Mpeg2Decoder(decoder::Decoder::new(self, device, limits))
    }

    /// Whether [`Vaapi::mpeg2_decoder`] on `device` decodes a Main profile stream of pictures of
    /// `size`, interlaced or not, and processes them as `process` says, if it does: seen by opening
    /// a session for each. The error is what the first picture would fail with.
    pub fn takes_mpeg2(
        &self,
        device: Option<usize>,
        size: [u32; 2],
        process: Option<&Process>,
        limits: &Limits,
    ) -> Result<(), DecodeError> {
        mpeg2::opens(self, device, (size, process), limits)
    }

    /// What processes pictures from host memory on the render node numbered `device`, or on the first
    /// whose driver does it for pictures of `size` at `bit_depth` bits, 8 or 10, as `process` says:
    /// seen by opening a session for them. At most `held` of the pictures made are held at once;
    /// `limits` bound the surfaces made.
    pub fn host_processor(
        &self,
        device: Option<usize>,
        (size, bit_depth): ([u32; 2], u8),
        (process, held): (Process, usize),
        limits: &Limits,
    ) -> Result<HostProcessor, DecodeError> {
        HostProcessor::open(self, device, (size, bit_depth), (process, held, limits))
    }

    /// A VP9 decoder, as [`Vaapi::h264_decoder`] opens one for H.264: profile 0, and profile 2
    /// at 10 bits, handed on as NV12 or P010, each frame at its own size.
    pub fn vp9_decoder(&self, device: Option<usize>, limits: &Limits) -> Vp9Decoder<'_> {
        Vp9Decoder(decoder::Decoder::new(self, device, limits))
    }
}

/// An H.264 decoder on one render node: give it the stream's NAL units in order, and it hands on
/// each decoded picture as NV12, in output order. After a failure it refuses further work.
pub struct H264Decoder<'a>(decoder::Decoder<'a, pieria_gpu::decode::Stream>);

/// An H.265 decoder on one render node: give it the stream's NAL units in order, and it hands on
/// each decoded picture as NV12 (8-bit) or P010 (10-bit), in output order. After a failure it
/// refuses further work.
pub struct HevcDecoder<'a>(decoder::Decoder<'a, pieria_gpu::decode::hevc::Stream>);

/// A VC-1 decoder on one render node: give it the stream's units in order, and it hands on each
/// decoded picture as NV12, in output order. After a failure it refuses further work.
pub struct Vc1Decoder<'a>(decoder::Decoder<'a, pieria_gpu::decode::vc1::Stream>);

/// An MPEG-2 decoder on one render node: give it the stream's bytes in order, in pieces of any
/// size, and it hands on each decoded frame as NV12, in output order. After a failure it refuses
/// further work.
pub struct Mpeg2Decoder<'a>(decoder::Decoder<'a, mpeg2::Stream>);

/// A VP9 decoder on one render node: give it the stream's chunks in order, each a frame or a
/// superframe, and it hands on each frame shown as NV12 (8-bit) or P010 (10-bit). After a
/// failure it refuses further work.
pub struct Vp9Decoder<'a>(decoder::Decoder<'a, pieria_gpu::decode::vp9::Stream>);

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

            /// Has each picture read out only where `wanted`, asked just before, says so: a
            /// picture it passes over isn't copied out of the GPU, nor waited for until its slot
            /// is decoded into again, and reaches the sink with its size and order and no
            /// samples (`data` empty), which saves reading pictures the caller won't look at.
            /// None, as at the start, reads every picture.
            pub fn set_wanted(&mut self, wanted: Option<Box<dyn FnMut() -> bool>>) {
                self.0.set_wanted(wanted);
            }

            /// Has pictures lent on the GPU rather than read out: each one `wanted` lets through
            /// goes to `to` first, then to the sink with its size and order and no samples. Set
            /// before the first unit; `spare` is how many pictures the taker may hold at once.
            /// Past that, and where a picture isn't its surface's top left corner as it stands
            /// (cropped on the left or the top, or range mapped), the picture is read out as
            /// without lending, and only the sink hears of it.
            pub fn set_lending(&mut self, spare: usize, to: Box<dyn FnMut(Picture)>) {
                self.0.set_lending(spare, to);
            }

            /// Has the pictures to come put out at another size or bit depth, changed on the GPU
            /// before they are read out or lent. A driver that doesn't is found out by the first
            /// picture, which fails with [`DecodeError::Unsupported`].
            pub fn set_process(&mut self, process: Process) {
                self.0.set_process(process);
            }

            /// Tags the units that follow: each picture they bring reports the tag
            /// ([`Frame::tag`]), as the Vulkan decoders' do.
            pub fn set_tag(&mut self, tag: Option<u64>) {
                self.0.set_tag(tag);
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
    HevcDecoder,
    "Takes the next NAL unit, whole with its header and without its start code, and hands \
     decoded pictures to `sink` as they're ready, in output order."
);
decoder_methods!(
    Vc1Decoder,
    "Takes the next unit: an Advanced profile stream's units, each without its start code; a \
     Simple or Main profile stream's annex L sequence layer, then each frame as stored. Hands \
     decoded pictures to `sink` as they're ready, in output order."
);
decoder_methods!(
    Mpeg2Decoder,
    "Takes the stream's next bytes, a picture of a file's or a piece of any size, and hands \
     decoded frames to `sink` as they're ready, in output order: a picture is decoded once the \
     bytes after it come."
);
decoder_methods!(
    Vp9Decoder,
    "Takes the next chunk, a frame or a superframe as a container stores it, and hands the \
     frames it shows to `sink` as they're decoded."
);
decoder_methods!(
    H264Decoder,
    "Takes the next NAL unit, whole with its header and without its start code, and hands \
     decoded pictures to `sink` as they're ready, in output order."
);

/// The machine's render nodes in the order `pieria gpu` numbers them, each with its GPU's
/// place on the PCI bus, from the system's device files alone: no driver is opened.
pub fn render_nodes() -> Vec<NodeAnswer> {
    nodes::list().0.into_iter().map(|n| n.answer).collect()
}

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
