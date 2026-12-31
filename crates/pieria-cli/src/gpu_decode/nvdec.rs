//! Choosing the interface for `pieria gpu-decode`: `--api` names the one a stream is decoded
//! through, Vulkan Video, VA-API (H.264, H.265, VC-1 and VP9, [`super::vaapi`]), NVIDIA's NVDEC
//! (AV1, H.264, H.265, VC-1 and VP9, and MPEG-2 for `transcode` alone, [`with_mpeg2`]) or the processor (H.264, H.265 and AV1, and VP9 under `auto`,
//! [`super::cpu`]).

use std::cell::OnceCell;

use pieria_core::{Limits, Threads};
use pieria_gpu::Gpu;
use pieria_gpu::decode::Codec;
use pieria_nvenc::nvdec::{
    Av1Decoder, H264Decoder, HevcDecoder, Mpeg2Decoder, Vc1Decoder, Vp9Decoder,
};
use pieria_vaapi::Vaapi;

use super::cpu;
use super::hosted::Hosted;
use super::run::{Handover, Stopped};
use super::vp9_choice::{self, Route};
use super::{Decoder, failure as decode_failure, no_gpu, vaapi};
use crate::{Failure, ending};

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
    /// Pieria's own H.264, H.265 and AV1 decoders, on the processor.
    Cpu,
}

impl Api {
    /// The interface `--api` names.
    pub(crate) fn named(name: &str) -> Option<Self> {
        match name {
            "auto" => Some(Self::Auto),
            "vulkan" => Some(Self::Vulkan),
            "vaapi" => Some(Self::Vaapi),
            "nvdec" => Some(Self::Nvdec),
            "cpu" => Some(Self::Cpu),
            _ => None,
        }
    }
}

/// Whether a stream of `codec` is decoded through NVDEC, as `api` asks; refuses NVDEC for a
/// codec it doesn't decode in Pieria. Pieria's own choice is Vulkan Video first: NVDEC takes an
/// AV1 stream over only where Vulkan Video can't decode it or stops partway
/// (docs/decisions/nvdec.md), and decodes H.264, H.265 and VC-1 only when asked for
/// (docs/decisions/gpu-vc1-decode.md). MPEG-2 is `transcode`'s to send there ([`with_mpeg2`]).
pub(crate) fn chosen(api: Api, codec: Codec) -> Result<bool, Failure> {
    match (api, codec) {
        (Api::Nvdec, Codec::Mpeg2 | Codec::Mpeg4 | Codec::Vp8) => Err(Failure::new(
            4,
            "NVDEC decodes only AV1, H.264, H.265, VC-1 and VP9 in Pieria so far",
        )),
        (Api::Nvdec, _) => Ok(true),
        (Api::Auto | Api::Vulkan | Api::Vaapi | Api::Cpu, _) => Ok(false),
    }
}

/// An NVDEC decoder of `codec` (AV1, H.264, H.265, MPEG-2, VC-1 or VP9) on the CUDA device numbered
/// `device` (0 if none is named).
pub(crate) fn decoder(
    codec: Codec,
    device: Option<usize>,
    limits: &Limits,
) -> Result<Decoder<'static>, Failure> {
    let device = u32::try_from(device.unwrap_or(0))
        .map_err(|_| Failure::new(4, "no CUDA device of that number"))?;
    match codec {
        Codec::Vc1 => Ok(Decoder::NvVc1(Box::new(Vc1Decoder::new(device, limits)))),
        Codec::Vp9 => Ok(Decoder::NvVp9(Box::new(Vp9Decoder::new(device, limits)))),
        Codec::H264 => Ok(Decoder::NvH264(Box::new(H264Decoder::new(device, limits)))),
        Codec::H265 => Ok(Decoder::NvH265(Box::new(HevcDecoder::new(device, limits)))),
        Codec::Mpeg2 => Ok(Decoder::NvMpeg2(Box::new(Mpeg2Decoder::new(
            device, limits,
        )))),
        _ => Ok(Decoder::Nvdec(Box::new(Av1Decoder::new(device, limits)))),
    }
}

/// Runs `body` with NVDEC's MPEG-2 decoder on `device`, as [`decoder`] opens it, its pictures processed
/// as [`open_decoder`]'s are.
pub(crate) fn with_mpeg2<R>(
    device: Option<usize>,
    limits: &Limits,
    body: impl FnOnce(&mut Decoder<'_>) -> Result<R, Stopped>,
) -> Result<R, Stopped> {
    let gpu = OnceCell::new();
    let nvdec = decoder(Codec::Mpeg2, device, limits)?;
    let mut decoder = Decoder::Hosted(Box::new(Hosted::new(nvdec, &gpu, limits)));
    let ran = body(&mut decoder);
    ending::leave(decoder);
    ending::leave(gpu);
    ran
}

/// Runs `body` with a decoder of `codec` through `api` on `device`: Pieria's own on the
/// processor, on `threads` (if none, as many as it takes by default, [`cpu::with_decoder`]),
/// where [`cpu::chosen`] says so, and for VP9 under `auto` with no `device` where no GPU decodes
/// it ([`vp9_choice::here`]); otherwise a GPU's, as [`open_decoder`] opens it.
pub(crate) fn with_decoder<R>(
    (api, codec, device): (Api, Codec, Option<usize>),
    (threads, limits): (Option<Threads>, &Limits),
    body: impl FnOnce(&mut Decoder<'_>) -> Result<R, Stopped>,
) -> Result<R, Stopped> {
    let undecoded =
        (api, codec, device) == (Api::Auto, Codec::Vp9, None) && vp9_choice::here(limits).is_none();
    if undecoded || cpu::chosen(api, codec, device, &|i| cpu::present(i, limits))? {
        return cpu::with_decoder(codec, (threads, limits), None, body);
    }
    let (gpu, mut va) = (OnceCell::new(), None);
    let mut decoder = open_decoder(&gpu, &mut va, api, codec, device, limits)?;
    let nvidia = matches!(decoder, Decoder::Hosted(_));
    let ran = body(&mut decoder);
    if nvidia {
        ending::leave(decoder);
        ending::leave(gpu);
    }
    ran
}

/// A decoder of `codec` through `api`, opening Vulkan into `gpu` or VA-API into `va` where it
/// is used ([`vaapi::chosen`]). Where Vulkan can't be opened for AV1, NVDEC may take the stream
/// over. NVDEC's decoder opens Vulkan into `gpu` only once its pictures are processed
/// ([`Hosted`]).
pub(crate) fn open_decoder<'g>(
    gpu: &'g OnceCell<Gpu>,
    va: &'g mut Option<Vaapi>,
    api: Api,
    codec: Codec,
    device: Option<usize>,
    limits: &Limits,
) -> Result<Decoder<'g>, Stopped> {
    if chosen(api, codec)? {
        let nvdec = decoder(codec, device, limits)?;
        return Ok(Decoder::Hosted(Box::new(Hosted::new(nvdec, gpu, limits))));
    }
    let vulkan_offers = |codec| vaapi::vulkan_offers(codec, limits);
    if vaapi::chosen(api, codec, device, &vulkan_offers, &vaapi::vaapi_offers)? {
        return Ok(vaapi::decoder(va, codec, device, limits)?);
    }
    if codec == Codec::Vc1 {
        // Vulkan Video has no VC-1, and the interfaces that have aren't chosen for it
        // (docs/decisions/gpu-vc1-decode.md).
        let why =
            "VC-1 is decoded only with --api vaapi or --api nvdec on a GPU, or with --api cpu";
        return Err(Failure::new(4, why).into());
    }
    let device = match (api, codec) {
        // Only a driver VP9 was seen to decode exactly through (docs/decisions/gpu-vp9-decode.md).
        (Api::Auto, Codec::Vp9) => {
            let exact = || vp9_choice::exact_vulkan(limits);
            let here = vp9_choice::here(limits).filter(|_| device.is_none());
            let route = here.map_or_else(
                || vp9_choice::route(device, &exact, &vp9_choice::exact_vaapi),
                Ok,
            )?;
            match route {
                Route::Vaapi(node) => return Ok(vaapi::decoder(va, codec, Some(node), limits)?),
                Route::Vulkan(index) => Some(index),
            }
        }
        _ => device,
    };
    let opened = Gpu::open(limits).map_err(|e| Stopped {
        failure: no_gpu(e),
        handover: match codec {
            Codec::Av1 => Handover::BeforeFrames,
            _ => Handover::No,
        },
        discard_output: false,
    })?;
    let gpu = gpu.get_or_init(|| opened);
    Ok(match codec {
        Codec::H264 => Decoder::H264(Box::new(gpu.h264_decoder(device, limits))),
        Codec::H265 => Decoder::H265(Box::new(gpu.hevc_decoder(device, limits))),
        Codec::Av1 => Decoder::Av1(Box::new(gpu.av1_decoder(device, limits))),
        Codec::Vc1 => return Err(Failure::new(4, "Vulkan Video doesn't decode VC-1").into()),
        // Always decoded on the processor (`cpu::chosen`).
        Codec::Mpeg2 | Codec::Mpeg4 | Codec::Vp8 => {
            let what = "Vulkan Video doesn't decode MPEG-2, MPEG-4 Part 2 or VP8";
            return Err(Failure::new(4, what).into());
        }
        Codec::Vp9 => Decoder::Vp9(Box::new(gpu.vp9_decoder(device, limits))),
    })
}

/// The exit status and message for an NVDEC error: as for Vulkan's decoders where the stream
/// stopped it, 4 where the machine has no NVDEC to use, 5 where the driver failed. Pictures of another
/// size than those to be kept on the GPU are said to have can still be decoded to host memory.
pub(crate) fn failure(e: pieria_nvenc::Error) -> Failure {
    match e {
        pieria_nvenc::Error::Decode(e) => decode_failure(e),
        e @ pieria_nvenc::Error::OtherSize { .. } => Failure::new(4, e.to_string()).by_driver(true),
        e if e.unavailable() => Failure::new(4, e.to_string()),
        e => Failure::new(5, e.to_string()),
    }
}
