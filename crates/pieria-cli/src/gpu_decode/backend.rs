//! Which interface decodes: Vulkan Video or VA-API, chosen as `docs/decisions/gpu-per-device.md`
//! says, and a decoder of either for each codec.

use std::time::Duration;

use pieria_core::Limits;
use pieria_gpu::decode::{Codec, Format, Stats};
use pieria_gpu::{Av1Decoder, Gpu, H264Decoder, HevcDecoder};
use pieria_vaapi::Vaapi;

use super::{Sink, failure, no_gpu, va_failure};
use crate::Failure;

/// The interface a stream is decoded through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Api {
    /// Vulkan Video, on any vendor's GPU whose driver offers it.
    Vulkan,
    /// VA-API, on AMD and Intel GPUs.
    Vaapi,
}

impl Api {
    /// The interface named on the command line.
    pub(crate) fn named(name: &str) -> Option<Self> {
        match name {
            "vulkan" => Some(Self::Vulkan),
            "vaapi" => Some(Self::Vaapi),
            _ => None,
        }
    }

    /// Its name in the summary.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Vulkan => "vulkan",
            Self::Vaapi => "vaapi",
        }
    }
}

/// The interface to decode `codec` through: the one asked for; Vulkan Video where a device
/// number was given without one (its numbering is Vulkan's), or where a Vulkan device offers the
/// codec's decoding by default; else VA-API where libva is there; else Vulkan, whose error then
/// says why nothing decodes.
pub(crate) fn choose(
    api: Option<Api>,
    device: Option<usize>,
    codec: Codec,
    limits: &Limits,
) -> Api {
    if let Some(api) = api {
        return api;
    }
    if device.is_some() {
        return Api::Vulkan;
    }
    let operation = match codec {
        Codec::H264 => "decode-h264",
        Codec::H265 => "decode-h265",
        Codec::Av1 => "decode-av1",
    };
    let vulkan = pieria_gpu::capabilities(limits).devices.iter().any(|d| {
        d.video
            .iter()
            .any(|o| o.operation == operation && o.extension && !o.profiles.is_empty())
    });
    if vulkan || Vaapi::open().is_err() {
        Api::Vulkan
    } else {
        Api::Vaapi
    }
}

/// An interface, opened.
pub(crate) enum Backend {
    Vulkan(Gpu),
    Vaapi(Box<Vaapi>),
}

/// Opens `api`.
pub(crate) fn open(api: Api, limits: &Limits) -> Result<Backend, Failure> {
    match api {
        Api::Vulkan => Gpu::open(limits).map(Backend::Vulkan).map_err(no_gpu),
        Api::Vaapi => Vaapi::open()
            .map(|v| Backend::Vaapi(Box::new(v)))
            .map_err(va_failure),
    }
}

impl Backend {
    /// A decoder of `codec` on the device numbered `device`, or the first that decodes it.
    pub(crate) fn decoder(
        &self,
        codec: Codec,
        device: Option<usize>,
        limits: &Limits,
    ) -> Result<Decoder<'_>, Failure> {
        Ok(match (self, codec) {
            (Self::Vulkan(g), Codec::H264) => {
                Decoder::H264(Box::new(g.h264_decoder(device, limits)))
            }
            (Self::Vulkan(g), Codec::H265) => {
                Decoder::H265(Box::new(g.hevc_decoder(device, limits)))
            }
            (Self::Vulkan(g), Codec::Av1) => Decoder::Av1(Box::new(g.av1_decoder(device, limits))),
            (Self::Vaapi(v), Codec::H264) => {
                Decoder::VaH264(Box::new(v.h264_decoder(device, limits)))
            }
            (Self::Vaapi(v), Codec::H265) => {
                Decoder::VaH265(Box::new(v.hevc_decoder(device, limits)))
            }
            (Self::Vaapi(v), Codec::Av1) => Decoder::VaAv1(Box::new(v.av1_decoder(device, limits))),
        })
    }
}

/// A decoder of any codec through either interface, each a few kilobytes of state.
pub(crate) enum Decoder<'a> {
    H264(Box<H264Decoder<'a>>),
    H265(Box<HevcDecoder<'a>>),
    Av1(Box<Av1Decoder<'a>>),
    VaH264(Box<pieria_vaapi::H264Decoder<'a>>),
    VaH265(Box<pieria_vaapi::HevcDecoder<'a>>),
    VaAv1(Box<pieria_vaapi::Av1Decoder<'a>>),
}

/// Calls the same method on any decoder, mapping each interface's errors to the command's.
macro_rules! either {
    ($decoder:expr, $d:ident => $call:expr) => {
        match $decoder {
            Decoder::H264($d) => $call,
            Decoder::H265($d) => $call,
            Decoder::Av1($d) => $call,
            Decoder::VaH264($d) => $call,
            Decoder::VaH265($d) => $call,
            Decoder::VaAv1($d) => $call,
        }
    };
}

macro_rules! fallible {
    ($decoder:expr, $d:ident => $call:expr) => {
        match $decoder {
            Decoder::H264($d) => $call.map_err(failure),
            Decoder::H265($d) => $call.map_err(failure),
            Decoder::Av1($d) => $call.map_err(failure),
            Decoder::VaH264($d) => $call.map_err(va_failure),
            Decoder::VaH265($d) => $call.map_err(va_failure),
            Decoder::VaAv1($d) => $call.map_err(va_failure),
        }
    };
}

impl Decoder<'_> {
    pub(crate) fn push(&mut self, unit: &[u8], sink: &mut Sink<'_>) -> Result<(), Failure> {
        fallible!(self, d => d.push(unit, sink))
    }
    pub(crate) fn finish(&mut self, sink: &mut Sink<'_>) -> Result<(), Failure> {
        fallible!(self, d => d.finish(sink))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_the_interface_asked_for_or_vulkan_with_a_device_number() {
        let limits = Limits::default();
        assert_eq!(
            choose(Some(Api::Vaapi), Some(0), Codec::H264, &limits),
            Api::Vaapi
        );
        assert_eq!(
            choose(Some(Api::Vulkan), None, Codec::Av1, &limits),
            Api::Vulkan
        );
        assert_eq!(choose(None, Some(1), Codec::H265, &limits), Api::Vulkan);
        assert_eq!(Api::named("vaapi"), Some(Api::Vaapi));
        assert_eq!(Api::named("vulkan").map(Api::name), Some("vulkan"));
        assert_eq!(Api::named("cuda"), None);
    }
}
