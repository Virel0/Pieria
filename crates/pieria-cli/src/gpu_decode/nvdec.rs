//! Choosing the interface for `pieria gpu-decode`: `--api` names the one a stream is decoded
//! through, Vulkan Video, VA-API (H.264 and H.265, [`super::vaapi`]) or NVIDIA's NVDEC (AV1
//! only).

use pieria_core::Limits;
use pieria_gpu::Gpu;
use pieria_gpu::decode::Codec;
use pieria_nvenc::nvdec::Av1Decoder;
use pieria_vaapi::Vaapi;

use super::run::{Handover, Stopped};
use super::{Decoder, failure as decode_failure, no_gpu, vaapi};
use crate::Failure;

/// The interface a stream is decoded through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Api {
    /// Pieria's choice.
    Auto,
    /// Vulkan Video.
    Vulkan,
    /// VA-API, on AMD and Intel GPUs.
    Vaapi,
    /// NVIDIA's NVDEC, through CUDA.
    Nvdec,
}

impl Api {
    /// The interface `--api` names.
    pub(crate) fn named(name: &str) -> Option<Self> {
        match name {
            "auto" => Some(Self::Auto),
            "vulkan" => Some(Self::Vulkan),
            "vaapi" => Some(Self::Vaapi),
            "nvdec" => Some(Self::Nvdec),
            _ => None,
        }
    }
}

/// Whether a stream of `codec` is decoded through NVDEC, as `api` asks; refuses NVDEC for a
/// codec it doesn't decode in Pieria. Pieria's own choice is Vulkan Video first: NVDEC takes an
/// AV1 stream over only where Vulkan Video can't decode it or stops partway
/// (docs/decisions/nvdec.md).
pub(crate) fn chosen(api: Api, codec: Codec) -> Result<bool, Failure> {
    match (api, codec) {
        (Api::Nvdec, Codec::Av1) => Ok(true),
        (Api::Nvdec, _) => Err(Failure::new(4, "NVDEC decodes only AV1 in Pieria so far")),
        (Api::Auto | Api::Vulkan | Api::Vaapi, _) => Ok(false),
    }
}

/// An NVDEC decoder on the CUDA device numbered `device` (0 if none is named).
pub(crate) fn decoder(device: Option<usize>, limits: &Limits) -> Result<Decoder<'static>, Failure> {
    let device = u32::try_from(device.unwrap_or(0))
        .map_err(|_| Failure::new(4, "no CUDA device of that number"))?;
    Ok(Decoder::Nvdec(Box::new(Av1Decoder::new(device, limits))))
}

/// A decoder of `codec` through `api`, opening Vulkan into `gpu` or VA-API into `va` where it
/// is used ([`vaapi::chosen`]). Where Vulkan can't be opened for AV1, NVDEC may take the stream
/// over.
pub(crate) fn open_decoder<'g>(
    gpu: &'g mut Option<Gpu>,
    va: &'g mut Option<Vaapi>,
    api: Api,
    codec: Codec,
    device: Option<usize>,
    limits: &Limits,
) -> Result<Decoder<'g>, Stopped> {
    if chosen(api, codec)? {
        return Ok(decoder(device, limits)?);
    }
    let vulkan_offers = |codec| vaapi::vulkan_offers(codec, limits);
    if vaapi::chosen(api, codec, device, &vulkan_offers, &vaapi::vaapi_offers)? {
        return Ok(vaapi::decoder(va, codec, device, limits)?);
    }
    let opened = Gpu::open(limits).map_err(|e| Stopped {
        failure: no_gpu(e),
        handover: match codec {
            Codec::Av1 => Handover::BeforeFrames,
            Codec::H264 | Codec::H265 => Handover::No,
        },
    })?;
    let gpu = gpu.insert(opened);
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
