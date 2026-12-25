//! `pieria gpu-decode` through VA-API, on AMD and Intel GPUs: whether a stream goes through it,
//! a decoder of it, and its errors' exit statuses. VA-API is chosen before decoding starts, never
//! as a stand-in partway (docs/decisions/gpu-vaapi.md).

use pieria_core::Limits;
use pieria_gpu::decode::Codec;
use pieria_vaapi::{DecodeError, DeviceStatus, Vaapi};

use super::Decoder;
use super::nvdec::Api;
use crate::Failure;

/// Why VA-API doesn't take MPEG-2.
const NO_MPEG2: &str = "MPEG-2 isn't decoded through VA-API yet";

/// Whether a stream of `codec` is decoded through VA-API, as `api` asks: always with `--api
/// vaapi` (which refuses AV1, not decoded through VA-API yet); with `auto`, for H.264 and H.265
/// with no `--device` (which numbers Vulkan's devices there), where `vulkan_offers` says no
/// Vulkan device offers the codec's decoding and `vaapi_offers` says a VA-API driver decodes one
/// of its profiles. VC-1 goes through VA-API only when asked for: Pieria doesn't choose a GPU
/// for it (docs/decisions/gpu-vc1-decode.md); VP9 under `auto` only where
/// [`super::vp9_choice::route`] sends it. Each is asked only when the answer depends on it.
pub(crate) fn chosen(
    api: Api,
    codec: Codec,
    device: Option<usize>,
    vulkan_offers: &dyn Fn(Codec) -> bool,
    vaapi_offers: &dyn Fn(Codec) -> bool,
) -> Result<bool, Failure> {
    match (api, codec) {
        (Api::Vaapi, Codec::Av1) => Err(Failure::new(4, "AV1 isn't decoded through VA-API yet")),
        (Api::Vaapi, Codec::Mpeg2) => Err(Failure::new(4, NO_MPEG2)),
        (Api::Vaapi, Codec::H264 | Codec::H265 | Codec::Vc1 | Codec::Vp9) => Ok(true),
        (Api::Auto, Codec::H264 | Codec::H265) if device.is_none() => {
            Ok(!vulkan_offers(codec) && vaapi_offers(codec))
        }
        (Api::Auto | Api::Vulkan | Api::Nvdec | Api::Cpu, _) => Ok(false),
    }
}

/// Whether a Vulkan device lists `codec`'s decoding with its extension and some profile, as it
/// does where its driver offers it by default.
pub(crate) fn vulkan_offers(codec: Codec, limits: &Limits) -> bool {
    let operation = match codec {
        Codec::H264 => "decode-h264",
        Codec::H265 => "decode-h265",
        Codec::Av1 => "decode-av1",
        Codec::Vc1 | Codec::Vp9 | Codec::Mpeg2 => return false,
    };
    pieria_gpu::capabilities(limits).devices.iter().any(|d| {
        d.video
            .iter()
            .any(|o| o.operation == operation && o.extension && !o.profiles.is_empty())
    })
}

/// Whether a render node whose VA-API driver started lists decoding for a profile of `codec`.
pub(crate) fn vaapi_offers(codec: Codec) -> bool {
    let prefix = match codec {
        Codec::H264 => "h264-",
        Codec::H265 => "hevc-",
        Codec::Av1 => "av1-",
        Codec::Vc1 => "vc1-",
        Codec::Vp9 => "vp9-",
        Codec::Mpeg2 => return false,
    };
    pieria_vaapi::capabilities()
        .devices
        .iter()
        .filter(|d| d.status == DeviceStatus::Available)
        .flat_map(|d| &d.profiles)
        .any(|p| p.profile.starts_with(prefix) && p.decode.is_some())
}

/// A VA-API decoder of `codec` on the render node numbered `device`, or the first that decodes
/// the stream, opening VA-API into `vaapi`.
pub(crate) fn decoder<'g>(
    vaapi: &'g mut Option<Vaapi>,
    codec: Codec,
    device: Option<usize>,
    limits: &Limits,
) -> Result<Decoder<'g>, Failure> {
    let vaapi = vaapi.insert(Vaapi::open().map_err(failure)?);
    match codec {
        Codec::H264 => Ok(Decoder::VaH264(Box::new(
            vaapi.h264_decoder(device, limits),
        ))),
        Codec::H265 => Ok(Decoder::VaH265(Box::new(
            vaapi.hevc_decoder(device, limits),
        ))),
        Codec::Vc1 => Ok(Decoder::VaVc1(Box::new(vaapi.vc1_decoder(device, limits)))),
        Codec::Av1 => Err(Failure::new(4, "AV1 isn't decoded through VA-API yet")),
        Codec::Vp9 => Ok(Decoder::VaVp9(Box::new(vaapi.vp9_decoder(device, limits)))),
        Codec::Mpeg2 => Err(Failure::new(4, NO_MPEG2)),
    }
}

/// The exit status and message for a decoding error through VA-API: 4 where libva or the
/// stream's decoding is missing here, 1 where writing failed, 5 where the driver failed.
pub(crate) fn failure(e: DecodeError) -> Failure {
    let code = match e {
        DecodeError::NoLibrary | DecodeError::Unsupported(_) => 4,
        DecodeError::Write(_) => 1,
        _ => 5,
    };
    Failure::new(code, e.to_string())
}
