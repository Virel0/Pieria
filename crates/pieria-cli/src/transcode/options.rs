//! Reading `pieria transcode`'s arguments.

use std::ffi::OsString;
use std::path::PathBuf;

use pieria_gpu::encode::RateControl;

use super::audio;
use super::encoders::{Choice, LIVE, VideoCodec, Wanted as EncoderWanted};
use crate::convert::mixing;
use crate::gpu_decode::Api;
use crate::gpu_decode::process::Wanted as Processing;

/// The QP used when neither `--qp` nor `--bitrate` is given, as `gpu-encode` uses.
const DEFAULT_QP: u8 = 23;
/// The least `--offset-ms` fMP4 segments with audio take: room for the AAC encoder's priming
/// (1,024 samples, 140 ms at its lowest rate) with the times of every run alike.
pub(crate) const FMP4_AUDIO_OFFSET_MS: i64 = 1000;
/// NVENC's preset unless `--preset` says: P4, as Melete asks ffmpeg for.
const DEFAULT_PRESET: u8 = 4;

/// What the command was asked to do.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Options {
    pub(crate) file: OsString,
    /// The folder of HLS segments, or the file for MP4 and Matroska.
    pub(crate) dir: PathBuf,
    pub(crate) video: usize,
    pub(crate) audio: Option<audio::Wanted>,
    /// Each segment's start, in nanoseconds on the file's timeline.
    pub(crate) starts: Vec<i64>,
    pub(crate) from: usize,
    /// What's written: as `--format` says, or HLS segments in the format the codec takes.
    pub(crate) format: Option<Format>,
    pub(crate) offset_ms: i64,
    pub(crate) encoder: EncoderWanted,
    /// The bit depth to encode at, when `--depth` gives it.
    pub(crate) depth: Option<u8>,
    /// The height to scale to, the width following as ffmpeg's `scale=-2:H` makes it.
    pub(crate) height: Option<u32>,
    /// The GPU's processing: `--scale`, `--filter`, `--matrix`, `--tonemap`.
    pub(crate) processing: Processing,
    pub(crate) subtitles: Option<OsString>,
    pub(crate) subtitle_stream: Option<usize>,
    pub(crate) fonts: Option<OsString>,
    /// The decoding interface `--api` names: as `gpu-decode` chooses with `auto`.
    pub(crate) api: Api,
}

/// What `--format` names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Format {
    /// HLS segments in MPEG-TS.
    Ts,
    /// HLS segments in fMP4.
    Fmp4,
    /// One MP4 file, its movie box first.
    Mp4,
    /// One Matroska file, the other tracks copied.
    Mkv,
}

impl Format {
    /// Its name, as `--format` and the summary give it.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Ts => "ts",
            Self::Fmp4 => "fmp4",
            Self::Mp4 => "mp4",
            Self::Mkv => "mkv",
        }
    }

    /// Whether it's one whole file rather than HLS segments.
    pub(crate) fn whole(self) -> bool {
        matches!(self, Self::Mp4 | Self::Mkv)
    }
}

impl Options {
    /// What's written: as `--format` says, or for H.265 and AV1 fMP4 segments and for H.264
    /// MPEG-TS segments, as Melete chooses.
    pub(crate) fn format(&self) -> Format {
        self.format.unwrap_or(match self.encoder.codec {
            VideoCodec::H265 | VideoCodec::Av1 => Format::Fmp4,
            VideoCodec::H264 => Format::Ts,
        })
    }
}

/// What the flags gave, before they're checked together.
#[derive(Default)]
struct Given {
    codec: Option<VideoCodec>,
    qp: Option<u8>,
    quality: Option<u8>,
    live: Option<bool>,
    bitrate: Option<u64>,
    cbr: Option<bool>,
    choice: Option<Choice>,
    quality_level: u32,
    preset: Option<u8>,
    device: Option<usize>,
    audio: Option<usize>,
    audio_codec: Option<audio::Become>,
    channels: Option<u8>,
    audio_bitrate: Option<u32>,
    levels: Option<pieria_downmix::Levels>,
    compress: Option<pieria_compress::Settings>,
}

/// Reads the arguments, after the command's name, or `None` where they aren't understood.
pub(crate) fn options(args: &[OsString]) -> Option<Options> {
    let [file, dir, flags @ ..] = args else {
        return None;
    };
    parse(file, dir, flags)
}

pub(super) fn parse(file: &OsString, dir: &OsString, flags: &[OsString]) -> Option<Options> {
    let mut o = Options {
        file: file.clone(),
        dir: PathBuf::from(dir),
        video: usize::MAX,
        audio: None,
        starts: Vec::new(),
        from: 0,
        format: None,
        offset_ms: 0,
        encoder: EncoderWanted {
            codec: VideoCodec::H264,
            choice: Choice::Auto,
            rate_control: Some(RateControl::ConstantQp(DEFAULT_QP)),
            quality: None,
            quality_level: 0,
            preset: DEFAULT_PRESET,
            device: None,
        },
        depth: None,
        height: None,
        processing: Processing::default(),
        subtitles: None,
        subtitle_stream: None,
        fonts: None,
        api: Api::Auto,
    };
    let mut given = Given::default();
    for pair in flags.chunks(2) {
        let [flag, value] = pair else { return None };
        take(&mut o, &mut given, flag.to_str()?, value)?;
    }
    finish(o, given)
}

/// Takes one flag and its value.
fn take(o: &mut Options, g: &mut Given, flag: &str, value: &OsString) -> Option<()> {
    if let Some(taken) = take_path(o, flag, value) {
        return taken.then_some(());
    }
    let value = value.to_str()?;
    let number = |v: &str| v.parse::<usize>().ok();
    match flag {
        "--video" => o.video = number(value)?,
        "--audio" => g.audio = Some(number(value)?),
        "--from" => o.from = number(value)?,
        "--offset-ms" => o.offset_ms = value.parse().ok()?,
        "--starts" => {
            o.starts = value
                .split(',')
                .map(|s| s.parse().ok())
                .collect::<Option<_>>()?;
        }
        "--format" => o.format = Some(format(value)?),
        "--codec" => g.codec = Some(codec(value)?),
        "--qp" => g.qp = Some(value.parse().ok()?),
        "--quality" => g.quality = Some(value.parse().ok().filter(|q| *q <= 51)?),
        "--speed" => g.live = Some(live(value)?),
        "--bitrate" => g.bitrate = Some(bits_per_second(value)?),
        "--rate-control" => g.cbr = Some(cbr(value)?),
        "--encoder" => g.choice = Some(Choice::named(value)?),
        "--quality-level" => g.quality_level = value.parse().ok()?,
        "--preset" => g.preset = Some(preset(value)?),
        "--device" => g.device = Some(number(value)?),
        "--api" => o.api = Api::named(value)?,
        "--depth" => o.depth = Some(value.parse().ok().filter(|d| matches!(d, 8 | 10))?),
        "--height" => o.height = Some(value.parse().ok().filter(|&h: &u32| h > 0)?),
        "--subtitle-stream" => o.subtitle_stream = Some(number(value)?),
        "--audio-codec" => g.audio_codec = Some(audio::Become::named(value)?),
        "--channels" => g.channels = Some(value.parse().ok().filter(|c| [1, 2, 6].contains(c))?),
        "--audio-bitrate" => g.audio_bitrate = Some(value.parse().ok().filter(|&k| k > 0)?),
        "--levels" => g.levels = Some(mixing::levels(value)?),
        "--compress" => g.compress = Some(pieria_compress::parse(value)?),
        other => {
            if !o.processing.take(other, value)? {
                return None;
            }
        }
    }
    Some(())
}

/// Takes a flag whose value is a path: `Some(true)` when taken, `None` when it isn't one.
fn take_path(o: &mut Options, flag: &str, value: &OsString) -> Option<bool> {
    match flag {
        "--subtitles" => o.subtitles = Some(value.clone()),
        "--fonts" => o.fonts = Some(value.clone()),
        _ => return None,
    }
    Some(true)
}

/// Checks the flags together and fills in what they leave to defaults.
fn finish(mut o: Options, g: Given) -> Option<Options> {
    let rising = o.starts.windows(2).all(|w| matches!(w, [a, b] if a < b));
    let whole = o.format.is_some_and(Format::whole);
    // A whole file is made from the start, keyframes every few seconds: no starts, no offset.
    let placed = if whole {
        o.starts.is_empty() && o.from == 0 && o.offset_ms == 0
    } else {
        rising && o.from < o.starts.len()
    };
    if o.video == usize::MAX || !placed {
        return None;
    }
    // Matroska copies every audio track as it is.
    if o.format == Some(Format::Mkv) && g.audio.is_some() {
        return None;
    }
    // `--scale` and `--height` both size the picture; `--depth` is the command's own.
    if o.height.is_some() && o.processing.scale.is_some() {
        return None;
    }
    o.encoder.codec = g.codec?;
    o.encoder.rate_control = match (g.qp, g.bitrate, g.cbr) {
        (Some(_), Some(_), _) | (Some(_), None, Some(_)) | (None, None, Some(_)) => return None,
        (Some(qp), None, None) => Some(RateControl::ConstantQp(qp)),
        (None, Some(b), Some(true)) => Some(RateControl::Cbr(b)),
        (None, Some(b), _) => Some(RateControl::Vbr(b)),
        // AV1's bitrate is the picture's level's, known once its size is (`encoders`).
        (None, None, None) if o.encoder.codec == VideoCodec::Av1 => None,
        (None, None, None) => Some(RateControl::ConstantQp(DEFAULT_QP)),
    };
    o.encoder.choice = g.choice.unwrap_or(Choice::Auto);
    // A constant quality and a speed are the processor's H.265 encoder's alone, named: `auto` would
    // take a GPU's.
    let its = (o.encoder.codec, o.encoder.choice) == (VideoCodec::H265, Choice::Cpu);
    if (g.quality.is_some() || g.live.is_some()) && !its {
        return None;
    }
    if g.quality.is_some() && (g.qp.is_some() || g.bitrate.is_some()) {
        return None;
    }
    o.encoder.quality = g.quality;
    // What is played as it is made is held to a bit rate.
    let live = g.live.unwrap_or(false);
    if live && g.bitrate.is_none() {
        return None;
    }
    // The processor's H.265 encoder has no quality levels but the one its speed stands for.
    o.encoder.quality_level = match (its, live) {
        (true, true) => LIVE,
        (true, false) => 0,
        (false, _) => g.quality_level,
    };
    o.encoder.preset = g.preset.unwrap_or(DEFAULT_PRESET);
    o.encoder.device = g.device;
    if o.depth == Some(10) && o.encoder.codec == VideoCodec::H264 {
        return None;
    }
    // AV1 on the processor or through Vulkan Video, named: `auto` chooses neither until the one
    // meets the speed rule and the other has been proven in use. MPEG-TS segments carry H.264 and
    // H.265 only.
    let av1 = o.encoder.codec == VideoCodec::Av1;
    let named = matches!(o.encoder.choice, Choice::Vulkan | Choice::Cpu);
    if av1 && (!named || o.format() == Format::Ts) {
        return None;
    }
    // Fonts and a subtitle stream are for subtitles only.
    if (o.fonts.is_some() || o.subtitle_stream.is_some()) && o.subtitles.is_none() {
        return None;
    }
    o.processing.burn = o.subtitles.is_some();
    // Check the flags now and the resolved size and depth once the source is open.
    if unprocessed(&o, &o.processing).is_some() && (o.processing.any() || o.height.is_some()) {
        return None;
    }
    o.audio = audio(&g)?;
    // fMP4 can't hold a time before zero, and the AAC encoder's first frame starts 1,024
    // samples before the audio: with audio, fMP4 needs its times moved on. Refused up front,
    // before an init segment or a first segment is written.
    if o.format() == Format::Fmp4 && o.audio.is_some() && o.offset_ms < FMP4_AUDIO_OFFSET_MS {
        return None;
    }
    Some(o)
}

/// The audio the flags ask for, if any: outside AAC no bit rate is taken, and a stream copied
/// isn't folded down or compressed. None where they don't go together.
fn audio(g: &Given) -> Option<Option<audio::Wanted>> {
    let changes = g.channels.is_some() || g.levels.is_some() || g.compress.is_some();
    let codec = g.audio_codec.unwrap_or_default();
    let Some(stream) = g.audio else {
        let flags = changes || g.audio_bitrate.is_some() || g.audio_codec.is_some();
        return (!flags).then_some(None);
    };
    let refused = match codec {
        audio::Become::Aac => false,
        audio::Become::Copy => changes || g.audio_bitrate.is_some(),
        audio::Become::Flac | audio::Become::Alac => g.audio_bitrate.is_some(),
    };
    (!refused).then_some(Some(audio::Wanted {
        stream,
        codec,
        channels: g.channels.unwrap_or(2),
        bit_rate: g.audio_bitrate,
        levels: g.levels,
        compress: g.compress,
    }))
}

fn format(value: &str) -> Option<Format> {
    [Format::Ts, Format::Fmp4, Format::Mp4, Format::Mkv]
        .into_iter()
        .find(|f| f.name() == value)
}

fn codec(value: &str) -> Option<VideoCodec> {
    match value {
        "h264" => Some(VideoCodec::H264),
        "h265" => Some(VideoCodec::H265),
        "av1" => Some(VideoCodec::Av1),
        _ => None,
    }
}

fn cbr(value: &str) -> Option<bool> {
    match value {
        "cbr" => Some(true),
        "vbr" => Some(false),
        _ => None,
    }
}

fn live(value: &str) -> Option<bool> {
    match value {
        "usual" => Some(false),
        "live" => Some(true),
        _ => None,
    }
}

/// NVENC's preset, `p1` to `p7`.
fn preset(value: &str) -> Option<u8> {
    let n: u8 = value.strip_prefix('p')?.parse().ok()?;
    (1..=7).contains(&n).then_some(n)
}

/// Bits per second: a number, or a number with `k` (thousands) or `M` (millions) after it.
fn bits_per_second(text: &str) -> Option<u64> {
    let (number, scale) = match text.as_bytes().last()? {
        b'k' => (text.get(..text.len() - 1)?, 1_000),
        b'M' => (text.get(..text.len() - 1)?, 1_000_000),
        _ => (text, 1),
    };
    number
        .parse::<u64>()
        .ok()?
        .checked_mul(scale)
        .filter(|&b| b > 0)
}

/// The furthest a segment may start from zero: 2^53 ns, about 104 days. Segment times are
/// written as seconds in 64-bit floats, exact only below it, and the audio's frame numbers and
/// shares of the bit rate stay far inside their integers.
const FURTHEST_START_NS: i64 = 1 << 53;

/// Refuses (status 2) `--starts` further than [`FURTHEST_START_NS`] from zero.
pub(crate) fn check_starts(o: &Options) -> Result<(), crate::Failure> {
    if o.starts
        .iter()
        .all(|s| s.unsigned_abs() <= FURTHEST_START_NS.unsigned_abs())
    {
        return Ok(());
    }
    Err(crate::Failure::new(
        2,
        "--starts takes times within 2^53 ns (about 104 days) of zero",
    ))
}

/// The named decoder that cannot apply the requested picture changes.
/// Keep VA-API processing on the existing plain size and depth path.
fn unprocessed(o: &Options, wanted: &Processing) -> Option<&'static str> {
    // Its pictures go through the pass, and whatever else is asked for, on a Vulkan device.
    #[cfg(feature = "dolby-vision-5")]
    if wanted.dolby_vision {
        return None;
    }
    match o.api {
        Api::Vaapi
            if o.encoder.choice == Choice::Vaapi
                && o.height.is_none_or(|h| h.is_multiple_of(2))
                && crate::gpu_decode::vaapi::plain(wanted) =>
        {
            None
        }
        Api::Vaapi => Some("vaapi"),
        Api::Cpu if o.encoder.choice != Choice::Cpu => Some("cpu"),
        Api::Cpu | Api::Auto | Api::Vulkan | Api::Nvdec => None,
    }
}

/// Why Dolby Vision profile 5 isn't put out with 8 bits but as SDR.
#[cfg(feature = "dolby-vision-5")]
const EIGHT_BIT_HDR10: &str = "Dolby Vision profile 5 becomes HDR10 only with 10 bits a sample: \
     --tonemap makes SDR of it for --codec h264 or --depth 8";

/// Refuses processing that doesn't go together ([`Processing::check`]), and `--api vaapi` or `cpu`
/// ([`unprocessed`], status 2) where the run processes pictures: a depth the source doesn't have
/// needs them as scaling does. Known only once the source's depth is, so checked before anything
/// starts rather than with the other flags.
pub(crate) fn check_api(o: &Options, processing: &Processing) -> Result<(), crate::Failure> {
    processing.check()?;
    #[cfg(feature = "dolby-vision-5")]
    if processing.dolby_vision && processing.tonemap.is_none() && processing.depth == Some(8) {
        return Err(crate::Failure::new(4, EIGHT_BIT_HDR10));
    }
    let Some(name) = unprocessed(o, processing) else {
        return Ok(());
    };
    if processing.any() {
        return Err(crate::Failure::new(
            2,
            format!(
                "--api {name} decodes without processing: \
                 this run changes the pictures' depth or size"
            ),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
