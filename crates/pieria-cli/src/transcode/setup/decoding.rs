//! What decodes a run's pictures, what processes them and what encodes them, settled before
//! decoding starts.

use std::cell::OnceCell;

use pieria_core::Limits;
use pieria_gpu::Gpu;
use pieria_gpu::decode::Codec;
use pieria_probe::Chroma;
use pieria_scale::MAX_SHRINK;

use crate::Failure;
use crate::gpu_decode::cpu;
use crate::gpu_decode::decoder::Decoder;
use crate::gpu_decode::nvdec::Api;
use crate::gpu_decode::process::Wanted;
use crate::gpu_decode::run::Stopped;
use crate::gpu_decode::vaapi;
use crate::gpu_decode::vp9_choice::{self, Route};
use crate::transcode::encode;
use crate::transcode::encoders::{Choice, Shape};
use crate::transcode::lending::nvdec_takes_mpeg2;
use crate::transcode::options::Options;
use crate::transcode::placement::Placement;

/// Why `--api nvdec` isn't given a stream the probe calls MPEG-1 or MPEG-2.
const NVDEC_MPEG2: &str = "NVDEC decodes only MPEG-2's Main and Simple profiles in Pieria so far";

/// The interface the video is decoded through, as `gpu-decode` chooses it: for `auto` where
/// pictures are processed, VA-API where its driver does it ([`processed_by_vaapi`]) and else
/// Vulkan Video; NVDEC for VC-1 where [`crate::transcode::vc1::auto`] takes it,
/// as Vulkan Video has no VC-1; the processor
/// (`cpu`) where `--api cpu` asks or `auto` finds no GPU interface ([`cpu::chosen`]). With the
/// processor and `--encoder auto`, the encoder, settled before decoding starts for pictures of
/// the source's size (`details`) at `depth` bits, `frame_rate` and `gop`
/// ([`encode::after_processor`]); none is status 4. With `--encoder cpu` that encoder, whatever
/// decodes, once it takes the settings.
/// H.264 of the kinds no GPU takes goes to the processor under `auto` ([`cpu::deep`]), and so
/// does VP9 no GPU takes ([`vp9_api`]). MPEG-2 goes to the
/// processor, its pictures processed or not ([`processed_on`]), but with `auto`
/// through VA-API where the encoder is VA-API's and its GPU takes the stream
/// ([`mpeg2_beside_encoder`]), and through NVDEC where `--api nvdec` names it and it takes the stream
/// ([`nvdec_takes_mpeg2`]). MPEG-4 Part 2 always goes to the processor.
pub(crate) fn decoding(
    o: &Options,
    processing: &Wanted,
    (codec, details): (Codec, &pieria_probe::Video),
    (depth, frame_rate, gop): (u8, [u32; 2], u32),
) -> Result<(Api, Option<Placement>), Failure> {
    if o.api == Api::Vaapi && processing.any() && !matches!(codec, Codec::H264 | Codec::H265) {
        return Err(Failure::new(
            4,
            "explicit VA-API processing requires AVC or HEVC",
        ));
    }
    if codec == Codec::Mpeg2 && details.chroma.is_some_and(|c| c != Chroma::Yuv420) {
        return Err(Failure::new(4, cpu::mpeg2::NOT_420));
    }
    let shape = Shape {
        size: processing.scale.unwrap_or([details.width, details.height]),
        depth,
        frame_rate,
        gop,
        aspect: None,
    };
    let here = o.encoder.choice == Choice::Cpu;
    if here {
        encode::processor::check(&o.encoder, &shape)?;
    }
    let api = match (o.api, codec) {
        (Api::Auto, Codec::Mpeg2 | Codec::Mpeg4 | Codec::Vp8) => Api::Cpu,
        (Api::Auto, Codec::H264) if cpu::deep::probed(details) => Api::Cpu,
        (Api::Auto, Codec::Vp9) if o.encoder.device.is_none() => {
            let encoder = matches!(o.encoder.choice, Choice::Auto | Choice::Vaapi);
            let resizes = |node| encoder && vaapi::plain(processing) && vaapi::node_processes(node);
            vp9_api(processing, vp9_choice::here(&Limits::default()), &resizes)
        }
        (Api::Auto, Codec::Vc1) => {
            let present = pieria_nvenc::nvdec::present;
            crate::transcode::vc1::auto(o.encoder.device, details.profile, &present)?
        }
        #[cfg(feature = "dolby-vision-5")]
        (Api::Auto, Codec::H265) if processing.dolby_vision => super::profile_5::api(o),
        (Api::Auto, _) if processed_by_vaapi(o, processing, codec) => Api::Vaapi,
        (Api::Auto, _) if processing.any() => Api::Vulkan,
        (api, _) => api,
    };
    if (api, codec) == (Api::Nvdec, Codec::Mpeg2) {
        if !nvdec_takes_mpeg2(details) {
            return Err(Failure::new(4, NVDEC_MPEG2));
        }
        return Ok((api, here.then_some(Placement::Processor)));
    }
    let limits = Limits::default();
    let present = |i| cpu::present(i, &limits);
    let undecoded = (o.api, api, codec) == (Api::Auto, Api::Cpu, Codec::Vp9);
    if !undecoded && !cpu::chosen(api, codec, o.encoder.device, &present)? {
        return Ok((api, here.then_some(Placement::Processor)));
    }
    let settled = match o.encoder.choice {
        Choice::Auto => Some(encode::after_processor(&o.encoder, &shape)?),
        Choice::Cpu => Some(Placement::Processor),
        Choice::Vulkan | Choice::Vaapi | Choice::Nvenc => None,
    };
    let mpeg2 = o.api == Api::Auto && codec == Codec::Mpeg2;
    if mpeg2 && mpeg2_beside_encoder(o, processing, details, settled) {
        return Ok((Api::Vaapi, settled));
    }
    Ok((Api::Cpu, settled))
}

/// The interface VP9 is decoded through under `auto` with no `--device`, `here` being the one a
/// GPU decodes it exactly through on this machine: that one, but for pictures processed VA-API
/// only where its driver on that render node `resizes` them as asked, for an encoder that may take
/// them there; the processor where that leaves none.
pub(crate) fn vp9_api(
    processing: &Wanted,
    here: Option<Route>,
    resizes: &dyn Fn(usize) -> bool,
) -> Api {
    match here {
        Some(_) if !processing.any() => Api::Auto,
        Some(Route::Vulkan(_)) => Api::Vulkan,
        Some(Route::Vaapi(node)) if resizes(node) => Api::Vaapi,
        Some(Route::Vaapi(_)) | None => Api::Cpu,
    }
}

/// [`decoding`], but on the processor as with `--api cpu` where `auto` finds no GPU for it: where
/// pictures are processed and the machine has no GPU interface to decode through, for what the
/// processor encodes ([`encode::processor::encodes`]) with the encoder left to choose or the
/// processor's, as it may then do all a GPU would; and, whatever encodes, where there are GPUs and
/// none decodes the codec ([`no_gpu_decodes`]).
pub(crate) fn decoding_anywhere(
    o: &Options,
    processing: &Wanted,
    (codec, details): (Codec, &pieria_probe::Video),
    (depth, frame_rate, gop): (u8, [u32; 2], u32),
) -> Result<(Api, Option<Placement>), Failure> {
    let limits = Limits::default();
    let present = |i| cpu::present(i, &limits);
    let vulkan = |codec| vaapi::vulkan_offers(codec, &limits);
    let encodes = matches!(o.encoder.choice, Choice::Auto | Choice::Cpu)
        && encode::processor::encodes(o.encoder.codec, depth);
    let mut o = o.clone();
    if o.api == Api::Auto
        && (processing.any()
            && encodes
            && cpu::chosen(Api::Auto, codec, o.encoder.device, &present)?
            || no_gpu_decodes(codec, o.encoder.device, &vulkan, &vaapi::vaapi_offers))
    {
        o.api = Api::Cpu;
    }
    decoding(&o, processing, (codec, details), (depth, frame_rate, gop))
}

/// Whether the processor decodes `codec` and no GPU does as `auto` would have it here, though one
/// may encode: neither a Vulkan device, as `vulkan_offers` says, nor for H.264 and H.265 a VA-API
/// driver, as `vaapi_offers` says. Not where `--device` names the GPU.
pub(crate) fn no_gpu_decodes(
    codec: Codec,
    device: Option<usize>,
    vulkan_offers: &dyn Fn(Codec) -> bool,
    vaapi_offers: &dyn Fn(Codec) -> bool,
) -> bool {
    let through_vaapi = match codec {
        Codec::H264 | Codec::H265 => true,
        // VA-API's decoder isn't written yet, so what a driver lists changes nothing.
        Codec::Av1 => false,
        // Settled in [`decoding`].
        Codec::Vc1 | Codec::Vp8 | Codec::Vp9 | Codec::Mpeg2 | Codec::Mpeg4 => return false,
    };
    device.is_none() && !vulkan_offers(codec) && !(through_vaapi && vaapi_offers(codec))
}

/// The render node to decode MPEG-2 on for the encoder `settled`, or else the one `o` names: a
/// VA-API encoder's own (none: the first that decodes it); no node for an encoder that takes
/// pictures from host memory, which the processor's are in already.
pub(crate) fn node_beside(o: &Options, settled: Option<Placement>) -> Option<Option<usize>> {
    match (settled, o.encoder.choice) {
        (Some(Placement::Vaapi(node)), _) => Some(node),
        (None, Choice::Vaapi) => Some(o.encoder.device),
        _ => None,
    }
}

/// Whether MPEG-2 of `details` is decoded on the GPU that encodes it, through VA-API, and
/// processed there as `processing` asks: where the driver takes it ([`vaapi::takes_mpeg2`]), and
/// the stream is of the Simple or Main profile, which are all VA-API has.
fn mpeg2_beside_encoder(
    o: &Options,
    processing: &Wanted,
    details: &pieria_probe::Video,
    settled: Option<Placement>,
) -> bool {
    let size = [details.width, details.height];
    // The probe's profile is H.262's identifier (Table 8-2): 4 Main, 5 Simple.
    matches!(details.profile, Some(4 | 5))
        && node_beside(o, settled)
            .is_some_and(|node| vaapi::takes_mpeg2(node, size, processing, &Limits::default()))
}

/// Whether pictures are processed by the VA-API driver that decodes them
/// ([`vaapi::processes`]), for an encoder that may take them there.
fn processed_by_vaapi(o: &Options, processing: &Wanted, codec: Codec) -> bool {
    let limits = Limits::default();
    let vulkan = |codec| vaapi::vulkan_offers(codec, &limits);
    let encoder = matches!(o.encoder.choice, Choice::Auto | Choice::Vaapi);
    let device = o.encoder.device;
    processing.any()
        && encoder
        && vaapi::processes(codec, device, processing, &vulkan, &vaapi::vaapi_processes)
}

/// Where the processor's pictures are processed, where `processing` asks for any: by the driver of
/// a VA-API encoder where only `auto` had the processor decode them ([`undecoded`]) and it does all
/// that's asked for ([`vaapi::processes_host`]); on the processor where it encodes them too, or
/// `auto` had it decode them and they're put out at 8 bits, and that's best ([`Wanted::stays`]),
/// which is also where those nothing is done to are handed over; and elsewhere on a Vulkan device
/// ([`processed_on`]), or without one there too if it does all that's asked for
/// ([`Wanted::on_processor`]). The last two refuse (status 4) pictures of `details` made more than
/// [`MAX_SHRINK`] times smaller, here before anything is written. They have `bits` a sample, if
/// that's known.
pub(crate) fn place(
    o: &Options,
    processing: &Wanted,
    (codec, details): (Codec, &pieria_probe::Video),
    (settled, bits): ((Api, Option<Placement>), Option<u8>),
) -> Result<Option<cpu::Place>, Failure> {
    let size = [details.width, details.height];
    let undecoded = processing.any() && undecoded(o, (codec, details), settled.0);
    let given = (size, bits.unwrap_or(8));
    let does = |&node: &_| vaapi::processes_host(node, given, processing, &Limits::default());
    let node = node_beside(o, settled.1).filter(|_| undecoded);
    if let Some(node) = node.filter(does) {
        return Ok(Some(cpu::Place::Vaapi(node)));
    }
    let all_here = settled == (Api::Cpu, Some(Placement::Processor));
    let here = all_here || undecoded && processing.depth != Some(10);
    let stays = here && processing.stays();
    // Its pass is a GPU's where a Vulkan device is beside the encoder or VA-API's decoder, which takes
    // the machine less, and the processor's for any of them where none is.
    #[cfg(feature = "dolby-vision-5")]
    let (here, stays) = match processing.dolby_vision {
        true => (true, all_here && stays),
        false => (here, stays),
    };
    let place = match stays {
        true => Some(cpu::Place::Here),
        false => match processed_on(o, processing, settled) {
            Err(f) if f.code == 4 && here && processing.on_processor() => Some(cpu::Place::Here),
            device => device?.map(cpu::Place::Device),
        },
    };
    let least = processing.scale.unwrap_or(size);
    let shrinks = |(&side, to): (&u32, u32)| side > to.saturating_mul(MAX_SHRINK);
    if place.is_some() && size.iter().zip(least).any(shrinks) {
        let why = format!("pictures may shrink at most {MAX_SHRINK} times along each axis");
        return Err(Failure::new(4, why));
    }
    Ok(place)
}

/// Whether `auto` settled on the processor (`api`) for a stream only because no GPU here decodes
/// its codec: MPEG-2, MPEG-4 Part 2, VP8 and the H.264 no GPU takes ([`cpu::deep`]) go there on every machine.
pub(crate) fn undecoded(
    o: &Options,
    (codec, details): (Codec, &pieria_probe::Video),
    api: Api,
) -> bool {
    let always = match codec {
        Codec::Mpeg2 | Codec::Mpeg4 | Codec::Vp8 => true,
        Codec::H264 => cpu::deep::probed(details),
        _ => false,
    };
    (o.api, api) == (Api::Auto, Api::Cpu) && !always
}

/// For video decoded through `api` as [`decoding`] settled, the Vulkan device that processes the
/// processor's pictures, where `processing` asks for any: beside the encoder
/// ([`encode::processed_beside`]). Settled before anything is written, so none is refused there.
/// A GPU's decoder processes its own pictures, but VA-API's those of Dolby Vision profile 5, which
/// a Vulkan device on its GPU does.
pub(crate) fn processed_on(
    o: &Options,
    processing: &Wanted,
    (api, settled): (Api, Option<Placement>),
) -> Result<Option<usize>, Failure> {
    #[cfg(feature = "dolby-vision-5")]
    if processing.dolby_vision && api == Api::Vaapi {
        return super::profile_5::beside_node(o).map(Some);
    }
    if api != Api::Cpu || !processing.any() {
        return Ok(None);
    }
    encode::processed_beside(settled, &o.encoder).map(Some)
}

/// Runs `body` with the decoder of a stream decoded through `api` whose pictures `host` processes, if
/// one does: the processor's, or VA-API's for Dolby Vision profile 5. A GPU's other pictures are
/// processed where they are.
pub(crate) fn with_host<R>(
    o: &Options,
    (api, codec): (Api, Codec),
    host: Option<(&OnceCell<Gpu>, cpu::Place)>,
    body: impl FnOnce(&mut Decoder<'_>) -> Result<R, Stopped>,
) -> Result<R, Stopped> {
    let limits = Limits::default();
    #[cfg(feature = "dolby-vision-5")]
    if let (Api::Vaapi, Some(host)) = (api, host) {
        return vaapi::with_decoder_at((codec, super::profile_5::node(o)), host, &limits, body);
    }
    let _ = (o, api);
    cpu::with_decoder_at(codec, (None, &limits), host, body)
}
