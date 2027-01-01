//! `pieria gpu-decode` through VA-API, on AMD and Intel GPUs: whether a stream goes through it,
//! a decoder of it, and its errors' exit statuses. VA-API is chosen before decoding starts, never
//! as a stand-in partway (docs/decisions/gpu-vaapi.md).

use pieria_core::Limits;
use pieria_gpu::decode::Codec;
use pieria_gpu::picture::{Colour, Process};
use pieria_vaapi::{DecodeError, Device, DeviceStatus, Profile, Vaapi};

use super::Decoder;
use super::nvdec::Api;
use super::process::Wanted;
use super::run::Stopped;
use super::vp9_choice::INTEL_IHD;
use crate::Failure;

/// Why `--api vaapi` doesn't take MPEG-2.
pub(crate) const NO_MPEG2: &str =
    "MPEG-2 goes through VA-API only where --api auto finds it does, in transcode";

/// Whether a stream of `codec` is decoded through VA-API, as `api` asks: always with `--api
/// vaapi` (which refuses AV1, not decoded through VA-API yet, and MPEG-2, which `transcode` alone
/// sends there, [`takes_mpeg2`]); with `auto`, for H.264 and H.265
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
        (Api::Vaapi, Codec::Mpeg4) => Err(Failure::new(4, super::cpu::NO_GPU_MPEG4)),
        (Api::Vaapi, Codec::Vp8) => Err(Failure::new(4, super::cpu::NO_GPU_VP8)),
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
    vulkan_device_offers(None, codec, limits)
}

/// [`vulkan_offers`] of the Vulkan device numbered `device` alone, if one is.
pub(crate) fn vulkan_device_offers(device: Option<usize>, codec: Codec, limits: &Limits) -> bool {
    let operation = match codec {
        Codec::H264 => "decode-h264",
        Codec::H265 => "decode-h265",
        Codec::Av1 => "decode-av1",
        Codec::Vc1 | Codec::Vp8 | Codec::Vp9 | Codec::Mpeg2 | Codec::Mpeg4 => return false,
    };
    let devices = pieria_gpu::capabilities(limits).devices;
    devices.iter().enumerate().any(|(i, d)| {
        let named = device.is_none_or(|device| device == i);
        let mut video = d.video.iter();
        named && video.any(|o| o.operation == operation && o.extension && !o.profiles.is_empty())
    })
}

/// Whether a render node whose VA-API driver started lists decoding for a profile of `codec`.
pub(crate) fn vaapi_offers(codec: Codec) -> bool {
    offers(codec, false)
}

/// Whether a render node's VA-API driver decodes a profile of `codec` and processes video.
pub(crate) fn vaapi_processes(codec: Codec) -> bool {
    offers(codec, true)
}

/// Whether the driver of the render node numbered `node` processes video.
pub(crate) fn node_processes(node: usize) -> bool {
    let devices = pieria_vaapi::capabilities().devices;
    let does = |d: &Device| d.profiles.iter().any(processes_video);
    devices.get(node).is_some_and(does)
}

/// Whether pictures of `codec` are decoded and processed through VA-API with `auto`: where they
/// would be decoded through it unprocessed ([`chosen`]), the driver processes video, and `wanted`
/// asks for no more than another size or bit depth, which leaves colours as they are. The shader
/// does everything else, and takes a filter by name.
pub(crate) fn processes(
    codec: Codec,
    device: Option<usize>,
    wanted: &Wanted,
    vulkan_offers: &dyn Fn(Codec) -> bool,
    vaapi_processes: &dyn Fn(Codec) -> bool,
) -> bool {
    plain(wanted)
        && chosen(Api::Auto, codec, device, vulkan_offers, vaapi_processes).unwrap_or(false)
}

/// Whether `wanted` asks for no more than what a VA-API driver does with a picture: another size, of
/// even sides, or bit depth.
pub(crate) fn plain(wanted: &Wanted) -> bool {
    let plain = Wanted {
        scale: wanted.scale,
        depth: wanted.depth,
        ..Wanted::default()
    };
    let even = wanted.scale.is_none_or(|s| s.iter().all(|v| v % 2 == 0));
    *wanted == plain && even
}

/// Whether the VA-API driver of the render node numbered `node`, or of the first that does, takes
/// pictures of a size and bit depth from host memory and changes them as `wanted` asks: seen by
/// opening it for them.
pub(crate) fn processes_host(
    node: Option<usize>,
    given: ([u32; 2], u8),
    wanted: &Wanted,
    limits: &Limits,
) -> bool {
    let process = pieria_vaapi::Process {
        size: wanted.scale,
        bit_depth: wanted.depth,
        ..pieria_vaapi::Process::default()
    };
    let opens = |va: Vaapi| va.host_processor(node, given, (process, 0), limits).is_ok();
    plain(wanted) && Vaapi::open().is_ok_and(opens)
}

/// Whether MPEG-2 of pictures of `size` is decoded, and changed as `wanted` asks, by the VA-API
/// driver of the render node numbered `node`, or of the first that decodes it: one the codec was
/// tried on ([`tried_on_mpeg2`]), and that opens for it. Where it doesn't, the stream goes to the
/// processor before anything is decoded or written.
pub(crate) fn takes_mpeg2(
    node: Option<usize>,
    size: [u32; 2],
    wanted: &Wanted,
    limits: &Limits,
) -> bool {
    let process = wanted.any().then(|| pieria_vaapi::Process {
        size: wanted.scale,
        bit_depth: wanted.depth,
        ..pieria_vaapi::Process::default()
    });
    let takes = |va: Vaapi| va.takes_mpeg2(node, size, process.as_ref(), limits).is_ok();
    plain(wanted)
        && tried_on_mpeg2(node, &pieria_vaapi::capabilities().devices)
        && Vaapi::open().is_ok_and(takes)
}

/// The VA-API drivers MPEG-2 was tried on, as they describe themselves (`vaQueryVendorString`):
/// their pictures were compared with ffmpeg's and `pieria-mpeg2`'s
/// (docs/observations/vaapi-mpeg2.md). H.262 lets samples differ between decoders, so another
/// driver joins once its were.
const MPEG2_DRIVERS: [&str; 1] = [INTEL_IHD];

/// Whether MPEG-2 was tried on the driver of the render node numbered `node` of `devices`; without
/// a number, on each that decodes it, as any of them may be the one that opens.
pub(crate) fn tried_on_mpeg2(node: Option<usize>, devices: &[Device]) -> bool {
    let tried = |d: &Device| {
        let vendor = d.vendor.as_deref().unwrap_or_default();
        MPEG2_DRIVERS.iter().any(|name| vendor.starts_with(name))
    };
    match node {
        Some(node) => devices.get(node).is_some_and(tried),
        None => devices.iter().filter(|d| lists(d, Codec::Mpeg2)).all(tried),
    }
}

fn processes_video(p: &Profile) -> bool {
    p.entrypoints.iter().any(|e| e == "video-processing")
}

/// What VA-API's decoders take of `p`: another size or bit depth; none where it asks for more.
pub(crate) fn process(p: &Process) -> Option<pieria_vaapi::Process> {
    let same = p.colour == Colour::Keep
        && p.input_siting == p.output_siting
        && p.input_full_range == p.output_full_range
        && p.burn_in.is_none();
    same.then_some(pieria_vaapi::Process {
        size: p.size,
        bit_depth: p.bit_depth,
        chroma_location: p.input_siting as u8,
        full_range: p.input_full_range,
    })
}

fn offers(codec: Codec, processing: bool) -> bool {
    pieria_vaapi::capabilities()
        .devices
        .iter()
        .any(|d| lists(d, codec) && (!processing || d.profiles.iter().any(processes_video)))
}

/// Whether the VA-API driver of `d` started and lists decoding for a profile of `codec`.
fn lists(d: &Device, codec: Codec) -> bool {
    let prefix = match codec {
        Codec::H264 => "h264-",
        Codec::H265 => "hevc-",
        Codec::Av1 => "av1-",
        Codec::Vc1 => "vc1-",
        Codec::Vp9 => "vp9-",
        Codec::Mpeg2 => "mpeg2-",
        // Never asked for: the processor decodes them.
        Codec::Mpeg4 | Codec::Vp8 => return false,
    };
    let decodes = |p: &Profile| p.profile.starts_with(prefix) && p.decode.is_some();
    d.status == DeviceStatus::Available && d.profiles.iter().any(decodes)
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
        Codec::Mpeg4 => Err(Failure::new(4, super::cpu::NO_GPU_MPEG4)),
        Codec::Vp8 => Err(Failure::new(4, super::cpu::NO_GPU_VP8)),
        Codec::Vp9 => Ok(Decoder::VaVp9(Box::new(vaapi.vp9_decoder(device, limits)))),
        Codec::Mpeg2 => Ok(Decoder::VaMpeg2(Box::new(
            vaapi.mpeg2_decoder(device, limits),
        ))),
    }
}

/// Runs `body` with the decoder [`decoder`] gives: for a stream already settled to go through
/// VA-API.
pub(crate) fn with_decoder<R>(
    (codec, device): (Codec, Option<usize>),
    limits: &Limits,
    body: impl FnOnce(&mut Decoder<'_>) -> Result<R, Stopped>,
) -> Result<R, Stopped> {
    let mut vaapi = None;
    body(&mut decoder(&mut vaapi, codec, device, limits)?)
}

/// [`with_decoder`], the pictures processed on a Vulkan device, for Dolby Vision profile 5's pass.
#[cfg(feature = "dolby-vision-5")]
pub(crate) fn with_decoder_at<R>(
    (codec, device): (Codec, Option<usize>),
    (vulkan, place): (&std::cell::OnceCell<pieria_gpu::Gpu>, super::cpu::Place),
    limits: &Limits,
    body: impl FnOnce(&mut Decoder<'_>) -> Result<R, Stopped>,
) -> Result<R, Stopped> {
    let mut vaapi = None;
    let decoder = decoder(&mut vaapi, codec, device, limits)?;
    let hosted = super::hosted::Hosted::placed(decoder, vulkan, place, limits);
    body(&mut Decoder::Hosted(Box::new(hosted)))
}

/// The exit status and message for a decoding error through VA-API: a stream error's own; 4 where libva or the
/// stream's decoding is missing here, 1 where writing failed, 5 where the driver failed.
pub(crate) fn failure(e: DecodeError) -> Failure {
    let code = match e {
        DecodeError::Stream(e) => return crate::failure(e),
        DecodeError::NoLibrary | DecodeError::Unsupported(_) => 4,
        DecodeError::Write(_) => 1,
        _ => 5,
    };
    use DecodeError as E;
    let driver = matches!(e, E::Va(..) | E::Driver(_) | E::Unsupported(_));
    Failure::new(code, e.to_string()).by_driver(driver)
}
