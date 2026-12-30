//! The video encoders `pieria transcode` encodes through, behind one interface: each encodes a
//! closed group of pictures at a time ([`VideoEncoder::segment`]), so a segment starts with an
//! IDR picture wherever the caller ends the one before.
//!
//! [`open`] opens the first of the encoders [`super::placement`] chose that takes the settings:
//! the one `--encoder` names, or with `auto` Vulkan Video then VA-API on the GPU that decoded.
//! NVENC is used only when asked for (stored copies use it, live segments Vulkan Video). The
//! processor's encoder isn't one of these: it runs on across the segments
//! ([`super::encode::processor`]). Another
//! encoder joins by implementing [`VideoEncoder`], a [`Placement`] of its own and an arm in
//! [`open`]; the command and its outputs don't change.

use std::io;

use pieria_core::Limits;
use pieria_gpu::Gpu;
use pieria_gpu::encode::{EncodeError, RateControl, Settings};
use pieria_nvenc::GpuPicture;
use pieria_vaapi::Picture;
use pieria_vaapi::encode::{Codec as VaCodec, Given};

use super::placement::Placement;
use crate::Failure;

/// The most pictures one call encodes; a segment longer than that gets another IDR picture
/// part way. H.264's picture order count then fits 16 bits.
pub(crate) const MOST_PICTURES: u32 = 1 << 15;

/// The codec video is encoded in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VideoCodec {
    H264,
    H265,
    /// AV1, on the processor, or through Vulkan Video only when `--encoder vulkan` asks: `auto`
    /// doesn't choose that until it has been proven in use (`docs/decisions/vulkan-av1-encode.md`).
    Av1,
}

impl VideoCodec {
    /// Its name in the summary.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::H264 => "h264",
            Self::H265 => "h265",
            Self::Av1 => "av1",
        }
    }
}

/// The encoder `--encoder` names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Choice {
    Auto,
    Vulkan,
    Vaapi,
    Nvenc,
    /// The processor, for H.264 at 8 bits and H.265 and AV1 at 8 or 10.
    Cpu,
}

impl Choice {
    pub(crate) fn named(name: &str) -> Option<Self> {
        Some(match name {
            "auto" => Self::Auto,
            "vulkan" => Self::Vulkan,
            "vaapi" => Self::Vaapi,
            "nvenc" => Self::Nvenc,
            "cpu" => Self::Cpu,
            _ => return None,
        })
    }
}

/// The [`Wanted::quality_level`] of pictures made as fast as they are played.
pub(crate) const LIVE: u32 = 1;

/// What the encoder is asked for, beside the pictures' size and rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Wanted {
    pub(crate) codec: VideoCodec,
    pub(crate) choice: Choice,
    /// None for AV1 without `--qp` or `--bitrate`: VBR at the bitrate its picture's size and
    /// rate get ([`rate_control`]).
    pub(crate) rate_control: Option<RateControl>,
    /// `--quality`, which goes before `rate_control`: only the processor's H.265 encoder has it.
    pub(crate) quality: Option<u8>,
    /// Vulkan's or VA-API's quality level, or for the processor's H.265 encoder [`LIVE`] where
    /// `--speed live` asks for it.
    pub(crate) quality_level: u32,
    /// NVENC's preset, 1 to 7.
    pub(crate) preset: u8,
    /// The device: Vulkan's, VA-API's render node or the CUDA device, in each one's numbering.
    pub(crate) device: Option<usize>,
}

/// The pictures an encoder is opened for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Shape {
    pub(crate) size: [u32; 2],
    /// 8 for NV12, 10 for P010.
    pub(crate) depth: u8,
    pub(crate) frame_rate: [u32; 2],
    /// Pictures per call at most.
    pub(crate) gop: u32,
    /// The pixels' shape, width to height, unless square or unsaid.
    pub(crate) aspect: Option<[u16; 2]>,
}

/// Where an encoder takes its next picture.
pub(crate) enum Room<'r> {
    /// Memory of the encoder's or its driver's, which the picture is copied into.
    Fixed(&'r mut [u8]),
    /// A buffer of a picture's size, which the picture's own may change places with.
    Buffer(&'r mut Vec<u8>),
    /// Such a buffer, or for a picture VA-API's decoder lent on the GPU, the picture itself.
    Lent(&'r mut Vec<u8>, &'r mut Option<Picture>),
    /// The same of a picture NVDEC left on the GPU.
    Nvidia(&'r mut Vec<u8>, &'r mut Option<GpuPicture>),
}

/// Fills a picture of the encoder's shape and says whether it did: no at the end of the
/// segment.
pub(crate) type Next<'a> = dyn FnMut(Room<'_>) -> io::Result<bool> + 'a;

/// A video encoder that encodes a closed group of pictures at a time.
pub(crate) trait VideoEncoder {
    /// The interface it encodes through, as the summary names it.
    fn api(&self) -> &'static str;
    /// The device's name.
    fn device(&self) -> String;
    /// Encodes pictures from `next` until it says no or [`Shape::gop`] are in, as one closed
    /// group of pictures: Annex B appended to `out`, starting with the parameter sets and an
    /// IDR picture, each picture's units after the one before's. Gives the pictures encoded.
    fn segment(&mut self, next: &mut Next<'_>, out: &mut Vec<u8>) -> Result<u32, Failure>;
}

/// Opens the first encoder of `placements` ([`super::placement`]) that takes `wanted` for
/// pictures of `shape`: Vulkan Video's opens into `gpu`. One that refuses the settings (status
/// 4) passes to the next; the last refusal is given where all refuse. VA-API's opens beside
/// `lent`, the first picture where the decoder lends them on the GPU.
pub(crate) fn open<'g>(
    gpu: &'g mut Option<Gpu>,
    wanted: &Wanted,
    (shape, lent): (&Shape, Option<&Picture>),
    placements: &[Placement],
) -> Result<Box<dyn VideoEncoder + 'g>, Failure> {
    let mut refused = None;
    let mut gpu = Some(gpu);
    for &placement in placements {
        let opened = match placement {
            Placement::Vulkan(device) => match gpu.take() {
                Some(gpu) => open_vulkan(gpu, wanted, shape, device),
                None => continue,
            },
            Placement::Vaapi(device) => open_vaapi(wanted, (shape, lent), device),
            Placement::Nvenc(device) => open_nvenc(wanted, shape, device),
            // Not opened here: `super::encode` runs it.
            Placement::Processor => continue,
        };
        match opened {
            Ok(encoder) => return Ok(encoder),
            Err(f) if f.code == 4 => refused = Some(f),
            Err(f) => return Err(f),
        }
    }
    Err(refused.unwrap_or_else(|| unsupported("no encoder here takes these settings")))
}

/// VA-API's encoder on render node `device`, or the first that takes the settings.
fn open_vaapi(
    wanted: &Wanted,
    (shape, lent): (&Shape, Option<&Picture>),
    device: Option<usize>,
) -> Result<Box<dyn VideoEncoder + 'static>, Failure> {
    let va_codec = match (wanted.codec, shape.depth) {
        (VideoCodec::H264, 8) => VaCodec::H264,
        (VideoCodec::H265, 8) => VaCodec::Hevc,
        (VideoCodec::H265, 10) => VaCodec::Hevc10,
        _ => {
            return Err(unsupported(
                "VA-API encodes H.264 at 8 bits, H.265 at 8 or 10",
            ));
        }
    };
    let settings = settings(wanted, shape);
    let limits = Limits::default();
    let encoder = match lent {
        Some(picture) => {
            let beside = (device, picture);
            pieria_vaapi::encode::open_beside(va_codec, beside, &settings, &limits)
        }
        None => pieria_vaapi::encode::open(va_codec, device, &settings, &limits),
    };
    Ok(Box::new(Vaapi(encoder.map_err(|e| vaapi_failure(&e))?)))
}

/// NVENC's encoder on CUDA device `device` (0 if none).
pub(crate) fn open_nvenc(
    wanted: &Wanted,
    shape: &Shape,
    device: Option<usize>,
) -> Result<Box<dyn VideoEncoder + 'static>, Failure> {
    let codec = nvenc_codec(wanted.codec, shape.depth)
        .ok_or_else(|| unsupported("NVENC encodes H.264 at 8 bits, H.265 at 8 or 10"))?;
    nvenc(wanted, shape, (codec, device), &Limits::default())
}

/// NVENC's codec for `codec` at `depth` bits, where it has one.
fn nvenc_codec(codec: VideoCodec, depth: u8) -> Option<pieria_nvenc::Codec> {
    match (codec, depth) {
        (VideoCodec::H264, 8) => Some(pieria_nvenc::Codec::H264),
        (VideoCodec::H265, 8) => Some(pieria_nvenc::Codec::Hevc),
        (VideoCodec::H265, 10) => Some(pieria_nvenc::Codec::Hevc10),
        _ => None,
    }
}

/// Vulkan Video's encoder, on `gpu` once opened: H.264 at 8 bits, or AV1 at 8 or 10 bits
/// where `--encoder vulkan` names it.
fn open_vulkan<'g>(
    gpu: &'g mut Option<Gpu>,
    wanted: &Wanted,
    shape: &Shape,
    device: Option<usize>,
) -> Result<Box<dyn VideoEncoder + 'g>, Failure> {
    let codec = vulkan_codec(wanted.codec, shape.depth)?;
    if (wanted.codec, wanted.choice) == (VideoCodec::Av1, Choice::Auto) {
        return Err(unsupported(
            "AV1 through Vulkan Video takes --encoder vulkan",
        ));
    }
    let limits = Limits::default();
    let gpu = match gpu {
        Some(gpu) => gpu,
        None => gpu.insert(Gpu::open(&limits).map_err(|e| vulkan_failure(&e))?),
    };
    let encoder = gpu
        .encoder(codec, device, &settings(wanted, shape))
        .map_err(|e| vulkan_failure(&e))?;
    Ok(Box::new(Vulkan(encoder)))
}

/// The Vulkan encoder's codec for `codec` at `depth` bits, or why it isn't one.
fn vulkan_codec(codec: VideoCodec, depth: u8) -> Result<pieria_gpu::encode::Codec, Failure> {
    use pieria_gpu::encode::Codec;
    match (codec, depth) {
        (VideoCodec::H264, 8) => Ok(Codec::H264),
        (VideoCodec::Av1, 8) => Ok(Codec::Av1),
        (VideoCodec::Av1, 10) => Ok(Codec::Av1_10),
        _ => Err(unsupported(
            "Vulkan Video encodes H.264 at 8 bits and AV1 at 8 or 10 here",
        )),
    }
}

/// The rate control `wanted` asks for, or else VBR at the bitrate `pieria-gpu` gives AV1
/// pictures of `shape`'s size and rate: a stream that claims the level of its size and rate and
/// keeps to its bitrate, where a constant quantizer bounds no bitrate
/// (`docs/decisions/vulkan-av1-encode.md`).
pub(crate) fn rate_control(wanted: &Wanted, shape: &Shape) -> RateControl {
    wanted.rate_control.unwrap_or_else(|| {
        RateControl::Vbr(pieria_gpu::encode::av1::default_bitrate(
            shape.size,
            shape.frame_rate,
        ))
    })
}

/// The settings Vulkan Video's and VA-API's encoders take.
fn settings(wanted: &Wanted, shape: &Shape) -> Settings {
    Settings {
        width: shape.size[0],
        height: shape.size[1],
        frame_rate: shape.frame_rate,
        rate_control: rate_control(wanted, shape),
        quality_level: wanted.quality_level,
        sample_aspect_ratio: shape.aspect,
        gop: shape.gop,
    }
}

struct Vulkan<'g>(pieria_gpu::H264Encoder<'g>);

impl VideoEncoder for Vulkan<'_> {
    fn api(&self) -> &'static str {
        "vulkan"
    }
    fn device(&self) -> String {
        self.0.device_name().to_owned()
    }
    fn segment(&mut self, next: &mut Next<'_>, out: &mut Vec<u8>) -> Result<u32, Failure> {
        let stats = self
            .0
            .encode_segment(&mut |picture| next(Room::Fixed(picture)), out)
            .map_err(|e| vulkan_failure(&e))?;
        Ok(stats.pictures)
    }
}

struct Vaapi(pieria_vaapi::encode::Encoder);

impl VideoEncoder for Vaapi {
    fn api(&self) -> &'static str {
        "vaapi"
    }
    fn device(&self) -> String {
        self.0.device_name().to_owned()
    }
    fn segment(&mut self, next: &mut Next<'_>, out: &mut Vec<u8>) -> Result<u32, Failure> {
        let mut given = |buffer: &mut Vec<u8>| {
            let mut lent = None;
            let filled = next(Room::Lent(buffer, &mut lent))?;
            Ok(match lent {
                Some(picture) => Given::Picture(picture),
                None => Given::from(filled),
            })
        };
        let stats = self
            .0
            .encode_segment_from(&mut given, out)
            .map_err(|e| vaapi_failure(&e))?;
        Ok(stats.pictures)
    }
}

/// NVENC, pushed a picture at a time: the first of each call as an IDR picture, and flushed at
/// the end of the call. Without lookahead, every picture can be taken then.
struct Nvenc {
    encoder: pieria_nvenc::NvidiaEncoder,
    picture: Vec<u8>,
    /// Whether the first picture came in host memory, as all after it do then.
    from_host: bool,
    gop: u32,
    packets: Vec<pieria_nvenc::Packet>,
}

fn nvenc(
    wanted: &Wanted,
    shape: &Shape,
    (codec, device): (pieria_nvenc::Codec, Option<usize>),
    limits: &Limits,
) -> Result<Box<dyn VideoEncoder + 'static>, Failure> {
    let rate_control = match rate_control(wanted, shape) {
        RateControl::ConstantQp(qp) => pieria_nvenc::RateControl::ConstantQp(qp),
        RateControl::Cbr(b) => pieria_nvenc::RateControl::Cbr(b),
        RateControl::Vbr(b) => pieria_nvenc::RateControl::Vbr(b),
    };
    let settings = pieria_nvenc::Settings {
        width: shape.size[0],
        height: shape.size[1],
        frame_rate: shape.frame_rate,
        rate_control,
        // Segments start where the caller says (`push_idr`), not every so many pictures.
        gop: u32::MAX,
        preset: wanted.preset,
        tuning: pieria_nvenc::Tuning::HighQuality,
        lookahead: 0,
        adaptive_quantisation: false,
        sample_aspect_ratio: shape.aspect,
    };
    let device = u32::try_from(device.unwrap_or(0))
        .map_err(|_| unsupported("no CUDA device of that number"))?;
    let bytes = limits
        .allocation(codec.frame_bytes(&settings), 0)
        .map_err(crate::failure)?;
    let encoder =
        pieria_nvenc::open_codec(codec, settings, device, limits).map_err(|e| nvenc_failure(&e))?;
    Ok(Box::new(Nvenc {
        encoder,
        picture: vec![0; bytes],
        from_host: false,
        gop: shape.gop,
        packets: Vec::new(),
    }))
}

impl VideoEncoder for Nvenc {
    fn api(&self) -> &'static str {
        "nvenc"
    }
    fn device(&self) -> String {
        "nvenc".to_owned()
    }
    fn segment(&mut self, next: &mut Next<'_>, out: &mut Vec<u8>) -> Result<u32, Failure> {
        let mut pictures = 0u32;
        self.packets.clear();
        while pictures < self.gop {
            let mut decoded = None;
            let room = match self.from_host {
                true => Room::Buffer(&mut self.picture),
                false => Room::Nvidia(&mut self.picture, &mut decoded),
            };
            let filled = next(room)
                .map_err(|e| Failure::new(5, format!("can't take a picture: {}", e.kind())))?;
            if !filled {
                break;
            }
            self.from_host = decoded.is_none();
            let (idr, packets) = (pictures == 0, &mut self.packets);
            let pushed = match &decoded {
                Some(picture) => self.encoder.push_decoded(picture, idr, packets),
                None if idr => self.encoder.push_idr(&self.picture, packets),
                None => self.encoder.push(&self.picture, packets),
            };
            pushed.map_err(|e| nvenc_failure(&e))?;
            pictures += 1;
        }
        self.encoder
            .flush(&mut self.packets)
            .map_err(|e| nvenc_failure(&e))?;
        for packet in self.packets.drain(..) {
            out.extend_from_slice(&packet.bytes);
        }
        Ok(pictures)
    }
}

fn unsupported(what: &str) -> Failure {
    Failure::new(4, what.to_owned())
}

/// Vulkan's encoding errors as `gpu-encode` gives them, but settings it can't take (from the
/// stream, not the arguments) mean no encoder here takes them: status 4.
fn vulkan_failure(e: &EncodeError) -> Failure {
    match e {
        EncodeError::Invalid(why) => unsupported(why),
        e => crate::gpu_encode::failure(e.clone()),
    }
}

/// VA-API's encoding errors likewise: 4 where no driver takes the settings, 5 where one failed.
fn vaapi_failure(e: &pieria_vaapi::encode::EncodeError) -> Failure {
    use pieria_vaapi::encode::EncodeError as E;
    let code = match e {
        E::Invalid(_) | E::NoLibrary | E::Unsupported(_) => 4,
        E::Write(_) => 1,
        _ => 5,
    };
    let driver = matches!(
        e,
        E::Va(..) | E::Driver(_) | E::Output(_) | E::Unsupported(_)
    );
    Failure::new(code, e.to_string()).by_driver(driver)
}

fn nvenc_failure(e: &pieria_nvenc::Error) -> Failure {
    let code = match e {
        pieria_nvenc::Error::Settings(_) => 4,
        e if e.unavailable() => 4,
        _ => 5,
    };
    Failure::new(code, e.to_string())
}

#[cfg(test)]
mod tests;
