//! A decoder of any codec through any interface: Vulkan Video, VA-API or NVDEC.

use std::time::Duration;

use pieria_gpu::decode::{Format, Stats};
use pieria_gpu::{Av1Decoder, H264Decoder, HevcDecoder};
use pieria_nvenc::nvdec::Av1Decoder as NvdecAv1Decoder;

use super::run::{Backend, Stopped};
use super::{Sink, failure, nvdec, vaapi};

/// A decoder of any codec, each a few kilobytes of state.
pub(crate) enum Decoder<'a> {
    H264(Box<H264Decoder<'a>>),
    H265(Box<HevcDecoder<'a>>),
    Av1(Box<Av1Decoder<'a>>),
    VaH264(Box<pieria_vaapi::H264Decoder<'a>>),
    VaH265(Box<pieria_vaapi::HevcDecoder<'a>>),
    Nvdec(Box<NvdecAv1Decoder>),
}

/// Calls the same method on any decoder.
macro_rules! either {
    ($decoder:expr, $d:ident => $call:expr) => {
        match $decoder {
            Decoder::H264($d) => $call,
            Decoder::H265($d) => $call,
            Decoder::Av1($d) => $call,
            Decoder::VaH264($d) => $call,
            Decoder::VaH265($d) => $call,
            Decoder::Nvdec($d) => $call,
        }
    };
}

impl Backend for Decoder<'_> {
    fn push(&mut self, nal: &[u8], sink: &mut Sink<'_>) -> Result<(), Stopped> {
        match self {
            Self::Nvdec(d) => d.push(nal, sink).map_err(|e| nvdec::failure(e).into()),
            Self::H264(d) => d.push(nal, sink).map_err(|e| failure(e).into()),
            Self::H265(d) => d.push(nal, sink).map_err(|e| failure(e).into()),
            Self::Av1(d) => d.push(nal, sink).map_err(Stopped::vulkan_av1),
            Self::VaH264(d) => d.push(nal, sink).map_err(|e| vaapi::failure(e).into()),
            Self::VaH265(d) => d.push(nal, sink).map_err(|e| vaapi::failure(e).into()),
        }
    }
    fn finish(&mut self, sink: &mut Sink<'_>) -> Result<(), Stopped> {
        match self {
            Self::Nvdec(d) => d.finish(sink).map_err(|e| nvdec::failure(e).into()),
            Self::H264(d) => d.finish(sink).map_err(|e| failure(e).into()),
            Self::H265(d) => d.finish(sink).map_err(|e| failure(e).into()),
            Self::Av1(d) => d.finish(sink).map_err(Stopped::vulkan_av1),
            Self::VaH264(d) => d.finish(sink).map_err(|e| vaapi::failure(e).into()),
            Self::VaH265(d) => d.finish(sink).map_err(|e| vaapi::failure(e).into()),
        }
    }
}

impl Decoder<'_> {
    /// The interface it decodes through, as the summary names it.
    pub(crate) fn api(&self) -> &'static str {
        match self {
            Self::H264(_) | Self::H265(_) | Self::Av1(_) => "vulkan",
            Self::VaH264(_) | Self::VaH265(_) => "vaapi",
            Self::Nvdec(_) => "nvdec",
        }
    }
    pub(crate) fn format(&self) -> Option<Format> {
        either!(self, d => d.format())
    }
    pub(crate) fn stats(&self) -> Stats {
        either!(self, d => d.stats())
    }
    pub(crate) fn setup_time(&self) -> Duration {
        either!(self, d => d.setup_time())
    }
    pub(crate) fn device_name(&self) -> Option<&str> {
        either!(self, d => d.device_name())
    }
}
