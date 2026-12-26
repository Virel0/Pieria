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
//! [`Gpu::h264_decoder`], [`Gpu::hevc_decoder`], [`Gpu::av1_decoder`] and [`Gpu::vp9_decoder`]
//! decode H.264, H.265, AV1 and VP9 through Vulkan Video ([`H264Decoder`], [`HevcDecoder`],
//! [`Av1Decoder`], [`Vp9Decoder`]), handing on NV12 or P010 pictures in output order; [`decode`] holds the streams' front ends, which say
//! what the GPU does with each picture.
//!
//! [`Gpu::encoder`] opens an H.264, H.265 or AV1 encoder on a device through Vulkan Video, which
//! encodes a segment at a time ([`VideoEncoder::encode_segment`]); [`encode`] holds its
//! settings, the plan made from a driver's answers, and the checks on what the driver writes.

#![deny(unsafe_code)]

pub mod decode;
mod driver;
pub mod encode;
mod names;
pub mod picture;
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

use decode::{DecodeError, Format, Frame, Stats};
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

    /// Each device's name and PCI vendor ID, in the order `pieria gpu` lists them, as the
    /// drivers gave them when Vulkan was opened: to find a device without asking each driver
    /// again what it can do.
    pub fn devices(&self) -> Vec<(String, u32)> {
        self.0.names()
    }

    /// Opens an H.264 encoder for `settings` on the device numbered `device` (in the order
    /// `pieria gpu` lists them), or on the first device that takes them.
    pub fn h264_encoder(
        &self,
        device: Option<usize>,
        settings: &Settings,
    ) -> Result<H264Encoder<'_>, EncodeError> {
        self.encoder(encode::Codec::H264, device, settings)
    }

    /// Opens an encoder for `settings` in `codec` (H.264, H.265 Main or Main 10, or AV1) on the
    /// device numbered `device` (in the order `pieria gpu` lists them), or on the first device
    /// that takes them.
    pub fn encoder(
        &self,
        codec: encode::Codec,
        device: Option<usize>,
        settings: &Settings,
    ) -> Result<VideoEncoder<'_>, EncodeError> {
        vulkan::encoder::open(&self.0, codec, device, settings).map(VideoEncoder)
    }

    /// An H.264 decoder that opens its session on the device numbered `device` (in the order
    /// `pieria gpu` lists them), or on the first device that decodes the stream, once the
    /// stream's first picture comes. `limits` bound each picture's slices and the parameter
    /// sets.
    pub fn h264_decoder(&self, device: Option<usize>, limits: &Limits) -> H264Decoder<'_> {
        H264Decoder(vulkan::decoder::Decoder::new(&self.0, device, limits))
    }

    /// An H.265 decoder, as [`Gpu::h264_decoder`] opens one for H.264: Main and Main 10
    /// streams, 4:2:0, handed on as NV12 or P010.
    pub fn hevc_decoder(&self, device: Option<usize>, limits: &Limits) -> HevcDecoder<'_> {
        HevcDecoder(vulkan::decoder::Decoder::new(&self.0, device, limits))
    }

    /// A picture processor for `settings` on the device numbered `device` (in the order
    /// `pieria gpu` lists them), or on the first that runs Pieria's compute shaders: it takes
    /// NV12 or P010 pictures from the host, one at a time, and hands each on as the settings
    /// say. `limits` bound each picture's bytes.
    pub fn picture_processor(
        &self,
        device: Option<usize>,
        settings: &picture::Settings,
        limits: &Limits,
    ) -> Result<PictureProcessor<'_>, DecodeError> {
        vulkan::compute::standalone::open(&self.0, device, settings, limits).map(PictureProcessor)
    }

    /// An AV1 decoder, as [`Gpu::h264_decoder`] opens one for H.264: Main profile streams,
    /// 4:2:0, handed on as NV12 or P010. `limits` bound each temporal unit's OBUs and each
    /// frame's tiles.
    pub fn av1_decoder(&self, device: Option<usize>, limits: &Limits) -> Av1Decoder<'_> {
        Av1Decoder(vulkan::decoder::Decoder::new(&self.0, device, limits))
    }

    /// A VP9 decoder, as [`Gpu::h264_decoder`] opens one for H.264: profile 0, and profile 2 at
    /// 10 bits, 4:2:0, handed on as NV12 or P010. `limits` bound each frame's size.
    pub fn vp9_decoder(&self, device: Option<usize>, limits: &Limits) -> Vp9Decoder<'_> {
        Vp9Decoder(vulkan::decoder::Decoder::new(&self.0, device, limits))
    }
}

/// An H.264 decoder on one GPU: give it the stream's NAL units in order, and it hands on each
/// decoded picture as NV12, in output order. After a failure it refuses further work.
pub struct H264Decoder<'a>(vulkan::decoder::Decoder<'a, decode::Stream>);

/// An H.265 decoder on one GPU: give it the stream's NAL units in order, and it hands on each
/// decoded picture as NV12 (8-bit) or P010 (10-bit), in output order. After a failure it refuses
/// further work.
pub struct HevcDecoder<'a>(vulkan::decoder::Decoder<'a, decode::hevc::Stream>);

/// An AV1 decoder on one GPU: give it the stream's temporal units in order, and it hands on each
/// frame shown as NV12 (8-bit) or P010 (10-bit), as decoded, without film grain
/// ([`Stats::grain_left_out`] counts the frames that had some). After a failure it refuses
/// further work.
pub struct Av1Decoder<'a>(vulkan::decoder::Decoder<'a, decode::av1::Stream>);

/// Where a VP9 frame's compressed header and tiles start in its bytes, and the DPB slot of each
/// of `LAST_FRAME` to `ALTREF_FRAME` (-1 for none), as a Vulkan Video decode of `job` names
/// them, its standard structures built besides; without a GPU, for the fuzz targets. Refused
/// where its tiles don't start inside its bytes.
#[doc(hidden)]
pub fn check_vulkan_vp9(job: &decode::vp9::Job) -> Result<([u32; 2], [i32; 3]), DecodeError> {
    vulkan::decoder::vp9_named(job)
}

/// A VP9 decoder on one GPU: give it the stream's frames in order, each frame or superframe as
/// a container stores it, and it hands on each frame shown as NV12 (8-bit) or P010 (10-bit), as
/// decoded. A frame larger than the first is refused. After a failure it refuses further work.
pub struct Vp9Decoder<'a>(vulkan::decoder::Decoder<'a, vulkan::decoder::Vp9Front>);

/// Pieria's compute shaders on one GPU, for pictures that come from the host
/// ([`picture`]). After a failure, other than handing a picture on, it refuses further work.
pub struct PictureProcessor<'a>(vulkan::compute::standalone::Processor<'a>);

impl PictureProcessor<'_> {
    /// The device's name.
    pub fn device_name(&self) -> &str {
        self.0.name()
    }

    /// The GPU time spent running the shader so far, from timestamps around it; `None` where
    /// the device's queue doesn't write timestamps.
    pub fn shader_time(&self) -> Option<std::time::Duration> {
        self.0.shader_time()
    }

    /// Runs the shader on `data`, a picture as the settings' input says, laid out as
    /// [`Frame::data`], and hands the result to `sink`, numbered `order`.
    pub fn process(
        &mut self,
        data: &[u8],
        order: i32,
        sink: &mut dyn FnMut(&Frame<'_>) -> std::io::Result<()>,
    ) -> Result<(), DecodeError> {
        self.0.process(data, order, sink)
    }

    /// Burns bitmaps into each picture after the shader ([`picture::burn`]), their colours
    /// turned into Y'CbCr as `coding` says, at the output's depth; `None` stops.
    pub fn set_burn_in(
        &mut self,
        coding: Option<picture::burn::Coding>,
    ) -> Result<(), DecodeError> {
        self.0.set_burn_in(coding)
    }

    /// As [`PictureProcessor::set_burn_in`], onto output whose transfer is `hdr` (PQ or HLG),
    /// as [`picture::Process::burn_in_hdr`] says; `None` for SDR output.
    pub fn set_burn_in_hdr(
        &mut self,
        coding: Option<picture::burn::Coding>,
        hdr: Option<picture::Transfer>,
    ) -> Result<(), DecodeError> {
        let target = coding.map(|coding| picture::burn::Target { coding, hdr });
        self.0.set_burn_in_to(target)
    }

    /// Has a pass before the shader turn the next pictures, each a 10-bit Dolby Vision
    /// profile 5 base layer, into HDR10 as `step` (its RPU's composer and conversion) says
    /// (the `dolby-vision-5` feature); the settings' input must then say 10-bit narrow-range
    /// with chroma at location 0, as the pass puts out. `None` stops.
    #[cfg(feature = "dolby-vision-5")]
    pub fn set_reshaped(
        &mut self,
        step: Option<&pieria_dolby_vision::Step>,
    ) -> Result<(), DecodeError> {
        self.0.set_reshaped(step)
    }

    /// As [`PictureProcessor::process`], burning `bitmaps` in, laid over the output picture
    /// in order, where [`PictureProcessor::set_burn_in`] asked for it.
    pub fn process_with(
        &mut self,
        data: &[u8],
        order: i32,
        bitmaps: &[picture::burn::Bitmap],
        sink: &mut dyn FnMut(&Frame<'_>) -> std::io::Result<()>,
    ) -> Result<(), DecodeError> {
        self.0.process_with(data, order, bitmaps, sink)
    }

    /// As [`PictureProcessor::process_with`], without waiting for the GPU to finish `picture`: its
    /// result goes to the `sink` of a later call, with its order and tag. A few pictures are on the
    /// GPU at once; results come in the order the pictures did, the last of them from
    /// [`PictureProcessor::finish`].
    pub fn queue(
        &mut self,
        picture: &Frame<'_>,
        bitmaps: &[picture::burn::Bitmap],
        sink: &mut dyn FnMut(&Frame<'_>) -> std::io::Result<()>,
    ) -> Result<(), DecodeError> {
        self.0.queue(picture, bitmaps, sink)
    }

    /// Hands on the pictures [`PictureProcessor::queue`] still has on the GPU, waiting for each.
    pub fn finish(
        &mut self,
        sink: &mut dyn FnMut(&Frame<'_>) -> std::io::Result<()>,
    ) -> Result<(), DecodeError> {
        self.0.finish(sink)
    }
}

/// The methods the decoders share.
macro_rules! decoder_methods {
    ($decoder:ident, $push:literal) => {
        impl<'a> $decoder<'a> {
            /// The device's name, once the first picture opened a session.
            pub fn device_name(&self) -> Option<&str> {
                self.0.name()
            }

            /// The device's number, in the order `pieria gpu` lists them, once the first
            /// picture opened a session: two devices may share a name.
            pub fn device_index(&self) -> Option<usize> {
                self.0.index()
            }

            /// The format the session was opened for, once it is.
            pub fn format(&self) -> Option<Format> {
                self.0.format()
            }

            /// What the stream held besides its pictures, so far.
            pub fn stats(&self) -> Stats {
                self.0.stats()
            }

            /// How long opening the session took (the device, the session and its pictures), once the
            /// first picture opened it.
            pub fn setup_time(&self) -> std::time::Duration {
                self.0.setup_time()
            }

            /// Has each picture go through Pieria's picture shader ([`picture`]) as `process`
            /// says before it's handed on, without leaving the GPU in between, or not with
            /// `None`. Give it before the first picture, as the session is opened for it; it may
            /// change later (as the stream's HDR metadata arrives, say), but not be turned on or
            /// off, nor grow its pictures past what the session's buffers, sized for the first
            /// processing given, hold. A change is for the pictures of the units pushed with the
            /// tag set now ([`Self::set_tag`]) and after: those before keep theirs, also when they come
            /// out later, as reordered pictures do ([`picture::Processes`]). Without tags it is for
            /// every picture still to come out.
            pub fn set_process(
                &mut self,
                process: Option<picture::Process>,
            ) -> Result<(), DecodeError> {
                self.0.set_process(process)
            }

            /// Has `overlays` give the bitmaps burned into each picture put out, where the
            /// processing asks for it ([`picture::Process::burn_in`]), after the picture
            /// shader; `None` gives none.
            pub fn set_overlays(
                &mut self,
                overlays: Option<Box<dyn picture::burn::Overlays + 'a>>,
            ) {
                self.0.set_overlays(overlays)
            }

            /// Has `reshaping` give each picture's Dolby Vision profile 5 RPU, as its tag finds
            /// it, so a pass before the picture shader turns the picture into HDR10 (the
            /// `dolby-vision-5` feature); `None` turns it off. Pictures must be processed
            /// ([`Self::set_process`]), as 10-bit HDR10 input with chroma at location 0.
            #[cfg(feature = "dolby-vision-5")]
            pub fn set_reshaping(
                &mut self,
                reshaping: Option<Box<dyn picture::dovi::Reshaping + 'a>>,
            ) {
                self.0.set_reshaping(reshaping)
            }

            /// Tags the units pushed from now on with `tag`, such as the place of the frame of
            /// a file they came from: the bitmaps burned into the pictures they bring are asked
            /// for with it ([`picture::burn::Overlays::tagged_bitmaps`]), and so is their
            /// processing ([`Self::set_process`]), for which tags must not fall.
            pub fn set_tag(&mut self, tag: Option<u64>) {
                self.0.set_tag(tag)
            }

            /// The GPU time spent in the picture shader so far, from timestamps around it;
            /// `None` without processing, or where the queue doesn't write timestamps.
            pub fn shader_time(&self) -> Option<std::time::Duration> {
                self.0.shader_time()
            }

            #[doc = $push]
            pub fn push(
                &mut self,
                nal: &[u8],
                sink: &mut dyn FnMut(&Frame<'_>) -> std::io::Result<()>,
            ) -> Result<(), DecodeError> {
                self.0.push(nal, sink)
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
    H264Decoder,
    "Takes the next NAL unit, whole with its header and without its start code, and hands \
     decoded pictures to `sink` as they're ready, in output order."
);
decoder_methods!(
    HevcDecoder,
    "Takes the next NAL unit, whole with its header and without its start code, and hands \
     decoded pictures to `sink` as they're ready, in output order."
);
decoder_methods!(
    Av1Decoder,
    "Takes the next temporal unit, in the low overhead bitstream format, and hands the frames \
     it shows to `sink` as they're ready, in order."
);
decoder_methods!(
    Vp9Decoder,
    "Takes the next frame or superframe, whole as a container stores it, and hands the frames \
     it shows to `sink` as they're ready, in order."
);

/// An H.264, H.265 or AV1 encoder on one GPU, encoding a segment at a time: each segment starts
/// with the parameter sets (AV1's sequence header) and an IDR picture (a key frame), and no
/// picture refers outside its segment.
pub struct VideoEncoder<'a>(vulkan::encoder::Encoder<'a>);

/// The encoder [`Gpu::h264_encoder`] opens: a [`VideoEncoder`] encoding H.264.
pub type H264Encoder<'a> = VideoEncoder<'a>;

impl VideoEncoder<'_> {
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

    /// H.264's parameter sets every segment starts with, as the driver wrote them (none for
    /// H.265), and whether it changed any field Pieria gave it.
    pub fn parameter_sets(&self) -> (Option<&ParameterSets>, bool) {
        self.0.parameter_sets()
    }

    /// The parameter sets every segment starts with, as Annex B: H.264's SPS and PPS, or
    /// H.265's VPS, SPS and PPS, as the driver wrote them; for AV1, the sequence header OBU.
    pub fn header(&self) -> &[u8] {
        self.0.header()
    }

    /// Encodes one segment of up to the planned number of pictures, each read by `next`, which
    /// fills a picture of the planned size, NV12 or for 10 bits P010 (the luma plane, then Cb
    /// and Cr interleaved at half size), and says whether it did; it says no at the end of the
    /// input. The segment is written to `out` as an Annex B byte stream, or for AV1 as temporal
    /// units of OBUs in the low overhead format, each with its temporal delimiter. After a
    /// failure the encoder refuses further segments.
    pub fn encode_segment(
        &mut self,
        next: &mut dyn FnMut(&mut [u8]) -> std::io::Result<bool>,
        out: &mut dyn std::io::Write,
    ) -> Result<SegmentStats, EncodeError> {
        self.0.encode_segment(next, out)
    }
}
