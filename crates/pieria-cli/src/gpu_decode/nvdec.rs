//! Choosing the interface for `pieria gpu-decode`: `--api` names the one a stream is decoded
//! through, Vulkan Video or NVIDIA's NVDEC (AV1 only).

use pieria_core::Limits;
use pieria_gpu::decode::Codec;
use pieria_nvenc::nvdec::Av1Decoder;

use pieria_gpu::Gpu;

use super::{Decoder, failure as decode_failure, no_gpu};
use crate::Failure;

/// The interface a stream is decoded through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Api {
    /// Pieria's choice.
    Auto,
    /// Vulkan Video.
    Vulkan,
    /// NVIDIA's NVDEC, through CUDA.
    Nvdec,
}

impl Api {
    /// The interface `--api` names.
    pub(crate) fn named(name: &str) -> Option<Self> {
        match name {
            "auto" => Some(Self::Auto),
            "vulkan" => Some(Self::Vulkan),
            "nvdec" => Some(Self::Nvdec),
            _ => None,
        }
    }
}

/// Whether a stream of `codec` is decoded through NVDEC, as `api` asks; refuses NVDEC for a
/// codec it doesn't decode in Pieria. Pieria's own choice is NVDEC for AV1 unless `--device`
/// names a Vulkan device: NVIDIA's Vulkan driver fails some AV1 frames that NVDEC decodes
/// (docs/observations/vulkan-av1-decode.md). Where NVDEC can't be used or doesn't decode the
/// stream, before any frame comes, the command decodes it through Vulkan Video instead.
pub(crate) fn chosen(api: Api, codec: Codec, device: Option<usize>) -> Result<bool, Failure> {
    match (api, codec) {
        (Api::Nvdec, Codec::Av1) => Ok(true),
        (Api::Nvdec, _) => Err(Failure::new(4, "NVDEC decodes only AV1 in Pieria so far")),
        (Api::Auto, Codec::Av1) => Ok(device.is_none()),
        (Api::Auto | Api::Vulkan, _) => Ok(false),
    }
}

/// An NVDEC decoder on the CUDA device numbered `device` (0 if none is named).
pub(crate) fn decoder(device: Option<usize>, limits: &Limits) -> Result<Decoder<'static>, Failure> {
    let device = u32::try_from(device.unwrap_or(0))
        .map_err(|_| Failure::new(4, "no CUDA device of that number"))?;
    Ok(Decoder::Nvdec(Box::new(Av1Decoder::new(device, limits))))
}

/// A decoder of `codec` through `api`, opening Vulkan into `gpu` where it is used.
pub(crate) fn open_decoder<'g>(
    gpu: &'g mut Option<Gpu>,
    api: Api,
    codec: Codec,
    device: Option<usize>,
    limits: &Limits,
) -> Result<Decoder<'g>, Failure> {
    if chosen(api, codec, device)? {
        return decoder(device, limits);
    }
    let gpu = gpu.insert(Gpu::open(limits).map_err(no_gpu)?);
    Ok(match codec {
        Codec::H264 => Decoder::H264(Box::new(gpu.h264_decoder(device, limits))),
        Codec::H265 => Decoder::H265(Box::new(gpu.hevc_decoder(device, limits))),
        Codec::Av1 => Decoder::Av1(Box::new(gpu.av1_decoder(device, limits))),
    })
}

/// The exit status and message for an NVDEC error: as for Vulkan's decoders where the stream
/// stopped it, 4 where the machine has no NVDEC to use, 5 where the driver failed.
pub(crate) fn failure(e: pieria_nvenc::Error) -> Failure {
    match e {
        pieria_nvenc::Error::Decode(e) => decode_failure(e),
        e if e.unavailable() => Failure::new(4, e.to_string()),
        e => Failure::new(5, e.to_string()),
    }
}
