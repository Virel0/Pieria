//! What decodes a run's pictures, what processes them and what encodes them, settled before
//! decoding starts.

use pieria_core::Limits;
use pieria_gpu::decode::Codec;
use pieria_probe::Chroma;
use pieria_scale::MAX_SHRINK;

use crate::Failure;
use crate::gpu_decode::cpu;
use crate::gpu_decode::nvdec::Api;
use crate::gpu_decode::process::Wanted;
use crate::gpu_decode::vaapi;
use crate::transcode::encode;
use crate::transcode::encoders::{Choice, Shape, VideoCodec};
use crate::transcode::options::Options;
use crate::transcode::placement::Placement;

/// The interface the video is decoded through, as `gpu-decode` chooses it: for `auto` where
/// pictures are processed, VA-API where its driver does it ([`processed_by_vaapi`]) and else
/// Vulkan Video; NVDEC for VC-1 where [`crate::transcode::vc1::auto`] takes it,
/// as Vulkan Video has no VC-1; the processor
/// (`cpu`) where `--api cpu` asks or `auto` finds no GPU interface ([`cpu::chosen`]). With the
/// processor and `--encoder auto`, the encoder, settled before decoding starts for pictures of
/// the source's size (`details`) at `depth` bits, `frame_rate` and `gop`
/// ([`encode::after_processor`]); none is status 4. With `--encoder cpu` that encoder, whatever
/// decodes, once it takes the settings.
/// H.264 of the kinds no GPU takes goes to the processor under `auto` ([`cpu::deep`]). MPEG-2 goes to the
/// processor, its pictures processed or not ([`processed_on`]), but with `auto`
/// through VA-API where the encoder is VA-API's and its GPU takes the stream
/// ([`mpeg2_beside_encoder`]).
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
        (Api::Auto, Codec::Mpeg2) => Api::Cpu,
        (Api::Auto, Codec::H264) if cpu::deep::probed(details) => Api::Cpu,
        (Api::Auto, Codec::Vc1) => {
            let present = pieria_nvenc::nvdec::present;
            crate::transcode::vc1::auto(o.encoder.device, details.profile, &present)?
        }
        (Api::Auto, _) if processed_by_vaapi(o, processing, codec) => Api::Vaapi,
        (Api::Auto, _) if processing.any() => Api::Vulkan,
        (api, _) => api,
    };
    let limits = Limits::default();
    let present = |i| cpu::present(i, &limits);
    if !cpu::chosen(api, codec, o.encoder.device, &present)? {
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

/// [`decoding`], but where pictures are processed and the machine has no GPU interface to decode
/// through, on the processor as with `--api cpu`: for H.264 at 8 bits, with the encoder left to
/// choose or the processor's, as it may then do all a GPU would.
pub(crate) fn decoding_anywhere(
    o: &Options,
    processing: &Wanted,
    (codec, details): (Codec, &pieria_probe::Video),
    (depth, frame_rate, gop): (u8, [u32; 2], u32),
) -> Result<(Api, Option<Placement>), Failure> {
    let limits = Limits::default();
    let present = |i| cpu::present(i, &limits);
    let encodes = matches!(o.encoder.choice, Choice::Auto | Choice::Cpu)
        && (o.encoder.codec, depth) == (VideoCodec::H264, 8);
    let mut o = o.clone();
    if o.api == Api::Auto
        && processing.any()
        && encodes
        && cpu::chosen(Api::Auto, codec, o.encoder.device, &present)?
    {
        o.api = Api::Cpu;
    }
    decoding(&o, processing, (codec, details), (depth, frame_rate, gop))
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

/// Where the processor's pictures are processed, where `processing` asks for any: on the processor
/// where it encodes them too and that's best ([`Wanted::stays`]), which is also where those nothing
/// is done to are handed over, and elsewhere on a Vulkan device ([`processed_on`]), or without one
/// there too if it does all that's asked for ([`Wanted::on_processor`]). Both refuse (status 4)
/// pictures of `size` made more than [`MAX_SHRINK`] times smaller, here before anything is written.
pub(crate) fn place(
    o: &Options,
    processing: &Wanted,
    (settled, size): ((Api, Option<Placement>), [u32; 2]),
) -> Result<Option<cpu::Place>, Failure> {
    let here = settled == (Api::Cpu, Some(Placement::Processor));
    let place = match here && processing.stays() {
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

/// For video decoded through `api` as [`decoding`] settled, the Vulkan device that processes the
/// processor's pictures, where `processing` asks for any: beside the encoder
/// ([`encode::processed_beside`]). Settled before anything is written, so none is refused there.
/// A GPU's decoder processes its own pictures.
pub(crate) fn processed_on(
    o: &Options,
    processing: &Wanted,
    (api, settled): (Api, Option<Placement>),
) -> Result<Option<usize>, Failure> {
    if api != Api::Cpu || !processing.any() {
        return Ok(None);
    }
    encode::processed_beside(settled, &o.encoder).map(Some)
}
