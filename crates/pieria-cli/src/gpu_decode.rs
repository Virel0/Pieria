//! `pieria gpu-decode IN -o OUT [--device N] [--api auto|vulkan|vaapi|nvdec|cpu]`: decodes an
//! H.264 or H.265 Annex B byte stream, an AV1 stream, or the H.264, H.265 or AV1 video of a
//! Matroska, MP4 or ASF file, on a GPU through Vulkan Video, VA-API or NVIDIA's NVDEC, or H.264,
//! H.265, AV1, VP8 or VP9 on the processor, and writes the pictures in output order, cropped as the stream
//! says, then prints a summary as one line of JSON, which names the interface that finished
//! (`api`).
//!
//! The pictures are raw, one after another: NV12 at 8 bits (each picture's luma plane, then its
//! Cb and Cr samples interleaved at half size), P010 at 10 bits (the same, each sample in the
//! top ten bits of two little-endian bytes). An output named `*.y4m` gets a YUV4MPEG2 stream
//! instead, with planar samples (`C420mpeg2`, or `C420p10` at 10 bits).
//!
//! An input that is a Matroska, WebM, MP4, QuickTime or ASF file (by its first bytes) has its video
//! stream decoded: the one `--video-stream N` names, numbered as `pieria probe` lists streams,
//! or its first ([`container`]). H.264 and H.265 go to the decoder as their elementary streams,
//! the configuration record's parameter sets first, AV1 as temporal units after its record's
//! OBUs, VP8 a frame and VP9 a frame or superframe at a time, and VC-1 from Matroska and ASF as
//! `pieria_remux::Elementary` lays it out. Of Dolby Vision, the base layer is decoded alone;
//! profile 5, which has none to
//! show alone, is refused (exit status 4), unless the `dolby-vision-5` feature is built and
//! `--dolby-vision 5` asks for it to be turned into HDR10 (`gpu_decode::dovi`). Otherwise the input
//! is an elementary stream: AV1 when named `*.obu` or `*.av1` (OBUs in the low overhead bitstream
//! format) or `*.ivf` (IVF), or when it begins as one of those does ([`av1::container`]), and
//! VP8 or VP9 when it is IVF whose header names it (`VP80`, `VP90`); H.265
//! when named `*.h265`, `*.265`, `*.hevc` or `*.hvc`, H.264 when named `*.h264`, `*.264`, `*.avc`
//! or `*.jsv`, VC-1's Advanced profile (annex E's start codes) when named `*.vc1`, and otherwise
//! as its first unit says ([`codec_of`]). AV1 frames are written as
//! decoded, without film grain; the summary counts those that had some (`grain_left_out`). The
//! device is the first that decodes the stream, unless `--device` names one (in the order `pieria
//! gpu` lists them: Vulkan's devices, or with `--api vaapi` its render nodes). Exit status 4 means
//! no GPU here decodes the stream: its profile, format or a coding tool isn't one the GPU path
//! takes, or no device offers it.
//!
//! `--api` chooses the interface ([`nvdec::chosen`], [`vaapi::chosen`], [`cpu::chosen`]):
//! `vulkan` alone, `vaapi` alone for H.264, H.265, VC-1 and VP9, `nvdec` alone for AV1, H.264,
//! H.265, VC-1 and VP9 on the CUDA device `--device` numbers (0 by default), or `cpu` alone for H.264,
//! H.265 and AV1, decoded by `pieria-h264`, `pieria-hevc` and `pieria-av1dec` on one thread more
//! than the processors offered, at most 16 (12 for AV1),
//! whatever GPUs the machine has (`--device` isn't used; another codec is
//! refused with status 4, as is what those three don't decode, and where such a picture comes part
//! way OUT is removed, if a regular file). Without it, or with `auto`, an H.264, H.265 or
//! AV1 stream with no `--device` is decoded on the processor where the machine has no GPU interface
//! at all:
//! no render node, no NVIDIA library for NVDEC and no Vulkan device that decodes video; H.264 of
//! 9 or 10 bits, or said to be High 10 or High 4:2:2, which no GPU interface here decodes, is on
//! every machine ([`cpu::deep`]).
//! Otherwise
//! an H.264 or H.265 stream with no `--device` goes through VA-API where no Vulkan device offers
//! the codec's decoding and a VA-API driver does, chosen before decoding starts; VC-1, which
//! Vulkan Video doesn't decode, is refused (status 4) unless `--api vaapi` or `nvdec` names an
//! interface for it (docs/decisions/gpu-vc1-decode.md); VP9 goes only through a driver it was seen
//! to decode
//! exactly through ([`vp9_choice`]), NVIDIA's Vulkan Video driver, or else with no `--device`
//! Intel's VA-API driver (docs/decisions/gpu-vp9-decode.md), and where neither is here is decoded
//! on the processor by `pieria-vp9`, on at most 12 threads (docs/decisions/vp9-cpu-path.md), or
//! with `--device` refused (status 4); VP8 always is, by `pieria-vp8`, and any interface but
//! `cpu` refuses it (docs/decisions/vp8-decoder.md); any other stream goes through Vulkan Video, and
//! NVDEC (on the first CUDA device) takes an AV1 stream over where Vulkan Video can't decode it,
//! before any frame is written, or stops partway because the driver failed: the stream is
//! decoded again from its start and the frames already written are passed over, counted in
//! `redecoded_frames` ([`run`]).
//!
//! `--scale`, `--filter`, `--depth`, `--matrix` and `--tonemap` put each picture through
//! Pieria's picture shader on the GPU before it's copied out ([`process`]): a new size, a
//! resampling filter (bicubic unless asked), an output bit depth, a change of Y'CbCr matrix,
//! or HDR (PQ or HLG) tone-mapped to SDR BT.709 for an SDR white of 203 cd/m2 (`sdr`) or N.
//! The summary then gives the output's size and the GPU's time in the shader. Only Vulkan
//! Video's decoders process pictures so far: with any of these, `auto` means `vulkan` (for VP9,
//! on a device of NVIDIA's driver only, [`vp9_choice::processed_device`]), so neither VA-API,
//! NVDEC nor the processor is chosen or takes over, and `--api vaapi`, `nvdec` or `cpu` is
//! refused.
//!
//! `--subtitles FILE` burns subtitles into each picture after that processing, on the GPU
//! ([`burn`]). Fonts are searched in order: FILE's attached fonts, those in `--fonts DIR`, the
//! system's fonts, then Noto Sans, built in. It processes pictures too, so the same holds.
//! FILE is a subtitle file, or a Matroska or WebM file (the input itself, or the one an
//! elementary stream came from), whose subtitle stream `--subtitle-stream N` picks, text or
//! pictures, with its attached fonts. Its subtitles are timed from the video stream decoded:
//! `--video-stream N` names the one stream both for decoding and for the subtitles' time zero,
//! the first picture the decoder puts out. Pictures of a stream read from a file are timed by
//! the file's timestamps. `--subtitle-offset SECONDS` (digits, up to nine after a point)
//! draws on each picture the subtitles due that much after its time, for a stream that starts
//! part-way into its file. The summary then counts subtitle pictures left out
//! (`subtitle_pictures_skipped`) and pictures timed before one already drawn
//! (`subtitle_times_held`).
//! On PQ or HLG pictures that aren't tone-mapped, subtitles' white is placed at BT.2408's HDR
//! reference white of 203 cd/m2. An elementary stream whose headers give no frame rate (and,
//! for AV1 in IVF, no timestamps) can't have subtitles burned in, nor can PQ or HLG pictures
//! that aren't tone-mapped and whose matrix isn't BT.2020's or is changed by `--matrix` (exit
//! status 4).

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read};
use std::path::Path;
use std::time::Instant;

use pieria_core::Limits;
use pieria_gpu::decode::{Codec, DecodeError, Frame};
use pieria_gpu::encode::EncodeError;
use pieria_headers::{nal, vc1};
use serde::Serialize;

use crate::{Failure, USAGE, open, print_json};

mod attempt;
mod av1;
pub(crate) mod burn;
pub(crate) mod container;
pub(crate) mod cpu;
pub(crate) mod decoder;
#[cfg(feature = "dolby-vision-5")]
pub(crate) mod dovi;
pub(crate) mod hosted;
pub(crate) mod nvdec;
mod options;
pub(crate) mod process;
pub(crate) mod run;
mod summary;
pub(crate) mod vaapi;
pub(crate) mod vp9_choice;
mod y4m;

use attempt::{Attempt, attempt};
use decoder::Decoder;
use run::Output;

pub(crate) use nvdec::Api;
pub(crate) use options::{Options, options, seconds_ns};

/// How much of the input is read at a time.
const CHUNK: usize = 1 << 20;

/// Why pictures a GPU decodes aren't made whole where they're interlaced.
pub(crate) const NO_GPU_DEINTERLACES: &str =
    "--deinterlace takes pictures decoded on the processor only";

/// The summary printed when the decode is done.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Summary {
    /// `vulkan`, `vaapi`, `nvdec` or `cpu`.
    pub(crate) api: &'static str,
    pub(crate) device: String,
    pub(crate) codec: &'static str,
    pub(crate) profile_idc: u8,
    pub(crate) level_idc: u8,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) coded_width: u32,
    pub(crate) coded_height: u32,
    pub(crate) interlaced: bool,
    pub(crate) bit_depth: u8,
    /// The pictures written: their size after processing on the GPU, if asked for.
    pub(crate) output_width: u32,
    pub(crate) output_height: u32,
    /// The pixel format written, at the output's depth.
    pub(crate) pixel_format: &'static str,
    pub(crate) frames: u64,
    /// Frames decoded again, not written again, where NVDEC took the stream over from Vulkan
    /// Video partway.
    pub(crate) redecoded_frames: u64,
    pub(crate) skipped_slices: u64,
    pub(crate) redundant_slices: u64,
    pub(crate) dropped_pictures: u64,
    pub(crate) skipped_pictures: u64,
    pub(crate) missing_references: u64,
    pub(crate) grain_left_out: u64,
    /// The whole command, from opening Vulkan to the last byte written.
    pub(crate) wall_seconds: f64,
    /// Opening the device, the session and its pictures, when the first picture came.
    pub(crate) setup_seconds: f64,
    /// The time spent in the decoder, less reading the input, writing the pictures and the
    /// setup. Pictures are decoded and copied out while the next are read, so this is the time
    /// the decoder held the run up, not the time the GPU was busy.
    pub(crate) decode_seconds: f64,
    /// Frames for each second of `decode_seconds`.
    pub(crate) pictures_per_second: f64,
    /// With processing asked for, the GPU's time in the picture shader, from timestamps around
    /// it, where the queue writes them; null otherwise.
    pub(crate) shader_seconds: Option<f64>,
    /// Frames for each second of `shader_seconds`.
    pub(crate) shader_pictures_per_second: Option<f64>,
    /// With subtitles burned in from a picture track, its pictures left out as they couldn't
    /// be laid on the output within the limits; null without subtitles.
    pub(crate) subtitle_pictures_skipped: Option<u64>,
    /// With subtitles burned in, pictures whose time came before one already drawn, drawn at
    /// that later time instead; null without subtitles.
    pub(crate) subtitle_times_held: Option<u64>,
}

/// Runs the command on its arguments (those after `gpu-decode`).
pub(crate) fn run(args: &[OsString]) -> Result<(), Failure> {
    let options = options(args).ok_or_else(|| Failure::new(2, USAGE.trim_end()))?;
    let summary = decode(&options)?;
    print_json(&summary)
}

/// The NAL units of an Annex B byte stream read a piece at a time: each runs from after a start
/// code (`00 00 01`) to the next, less the zero bytes before that one. A unit longer than
/// `limits` allow is refused.
pub(crate) struct Units<R> {
    input: R,
    /// The input read and not yet handed on in full.
    buffer: Vec<u8>,
    /// Where in `buffer` the unit being read starts.
    start: usize,
    /// How far `buffer` has been searched for a start code.
    searched: usize,
    /// Whether a start code has been found: before it, bytes are skipped.
    started: bool,
    ended: bool,
    most: usize,
    /// The bytes read.
    pub(crate) bytes: u64,
}

impl<R: Read> Units<R> {
    pub(crate) fn new(input: R, limits: &Limits) -> Self {
        Self {
            input,
            buffer: Vec::new(),
            start: 0,
            searched: 0,
            started: false,
            ended: false,
            most: usize::try_from(limits.max_allocation).unwrap_or(usize::MAX),
            bytes: 0,
        }
    }

    /// The next unit, or None at the end of the input.
    pub(crate) fn next_unit(&mut self) -> io::Result<Option<Vec<u8>>> {
        loop {
            let from = self.searched.saturating_sub(2).max(self.start);
            let found = self
                .buffer
                .get(from..)
                .and_then(|rest| rest.windows(3).position(|w| w == [0, 0, 1]))
                .map(|at| from + at);
            if let Some(at) = found {
                let unit = self.buffer.get(self.start..at).map(<[u8]>::to_vec);
                self.start = at + 3;
                self.searched = self.start;
                if std::mem::replace(&mut self.started, true)
                    && let Some(unit) = unit.and_then(trimmed)
                {
                    return Ok(Some(unit));
                }
                continue;
            }
            self.searched = self.buffer.len();
            if self.ended {
                let rest = self.buffer.get(self.start..).map(<[u8]>::to_vec);
                self.start = self.buffer.len();
                return Ok(rest.filter(|_| self.started).and_then(trimmed));
            }
            if !self.started {
                // Before the first start code: keep only what may begin one.
                self.start = self.buffer.len().saturating_sub(2);
            }
            if self.buffer.len() - self.start > self.most {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "a NAL unit larger than the limits allow",
                ));
            }
            self.fill()?;
        }
    }

    /// Moves the unit being read to the front of the buffer and reads the next piece of the
    /// input after it, or notes the input's end.
    fn fill(&mut self) -> io::Result<()> {
        self.buffer.drain(..self.start);
        self.searched -= self.start;
        self.start = 0;
        let at = self.buffer.len();
        self.buffer.resize(at + CHUNK, 0);
        let read = loop {
            match self
                .input
                .read(self.buffer.get_mut(at..).unwrap_or(&mut []))
            {
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                other => break other,
            }
        };
        let n = read.inspect_err(|_| self.buffer.truncate(at))?;
        self.buffer.truncate(at + n);
        self.bytes += n as u64;
        self.ended = n == 0;
        Ok(())
    }
}

/// A unit less the zero bytes after it, which belong to the next start code; None if nothing
/// is left.
fn trimmed(mut unit: Vec<u8>) -> Option<Vec<u8>> {
    let zeros = unit.iter().rev().take_while(|&&b| b == 0).count();
    unit.truncate(unit.len() - zeros);
    (!unit.is_empty()).then_some(unit)
}

/// The codec of a stream named `input` whose first NAL unit is `first`: by the name's
/// extension, else H.265 if the unit's two-byte header names a video, sequence or picture
/// parameter set, an access unit delimiter or a prefix SEI message of the base layer and the
/// lowest sub-layer, as H.265 streams begin, else VC-1 if the unit is a VC-1 sequence header
/// that reads, else H.264. As H.264 headers those first bytes are units no H.264 stream begins
/// with (an SEI message marked as a reference, an unspecified type, a data partition, a subset
/// sequence parameter set without a sequence parameter set before it), so they don't mix up.
pub(crate) fn codec_of(input: &OsStr, first: Option<&[u8]>) -> Codec {
    let extension = Path::new(input)
        .extension()
        .and_then(OsStr::to_str)
        .map(str::to_ascii_lowercase);
    match extension.as_deref() {
        Some("h265" | "265" | "hevc" | "hvc") => return Codec::H265,
        Some("h264" | "264" | "avc" | "jsv") => return Codec::H264,
        Some("vc1") => return Codec::Vc1,
        _ => {}
    }
    match first {
        Some([0x40 | 0x42 | 0x44 | 0x46 | 0x4E, 0x01, ..]) => Codec::H265,
        Some([vc1::SEQUENCE_HEADER, rest @ ..])
            if vc1::parse_sequence_header(&nal::rbsp(rest)).is_ok() =>
        {
            Codec::Vc1
        }
        _ => Codec::H264,
    }
}

/// The input, split as its codec is: NAL units, or AV1's temporal units.
enum Input<R> {
    Nal(Units<R>),
    Av1(av1::TemporalUnits<R>),
}

impl<R: Read> Input<R> {
    fn next_unit(&mut self) -> io::Result<Option<Vec<u8>>> {
        match self {
            Self::Nal(units) => units.next_unit(),
            Self::Av1(units) => units.next_unit(),
        }
    }
}

/// Where decoded pictures go.
pub(crate) type Sink<'a> = dyn FnMut(&Frame<'_>) -> io::Result<()> + 'a;

/// Why reading the input failed.
fn read_failure(e: io::Error) -> Failure {
    Failure::new(3, format!("can't read the input: {}", e.kind()))
}

/// An input file split into units, its first unit, and its codec.
type Opened = (Input<BufReader<File>>, Option<Vec<u8>>, Codec);

/// The input split into units as its codec is, its first unit, and its codec.
fn open_input(name: &OsString, limits: &Limits) -> Result<Opened, Failure> {
    let mut input = BufReader::with_capacity(CHUNK, open(name)?);
    let head = input.fill_buf().map_err(read_failure)?.to_vec();
    let mut units = match av1::container(name, &head) {
        Some(container) => {
            let most = usize::try_from(limits.max_allocation).unwrap_or(usize::MAX);
            Input::Av1(av1::TemporalUnits::new(input, container, most))
        }
        None => Input::Nal(Units::new(input, limits)),
    };
    let first = units.next_unit().map_err(read_failure)?;
    let codec = match &units {
        Input::Av1(units) if units.vp8 => Codec::Vp8,
        Input::Av1(units) if units.vp9 => Codec::Vp9,
        Input::Av1(_) => Codec::Av1,
        Input::Nal(_) => codec_of(name, first.as_deref()),
    };
    Ok((units, first, codec))
}

/// Decodes the input as the options say: through the interface `--api` names, or as Pieria
/// chooses, on the processor, through VA-API or Vulkan Video, with NVDEC taking AV1 over where
/// Vulkan Video can't decode it or stops partway ([`run`]). With processing asked for, only
/// Vulkan Video.
fn decode(options: &Options) -> Result<Summary, Failure> {
    let started = Instant::now();
    let chosen = container::choose(&options.input, options.video_stream, &Limits::default())?;
    if chosen.is_none() && options.video_stream.is_some() && options.subtitles.is_none() {
        return Err(Failure::new(
            4,
            "--video-stream names a video stream of a Matroska, MP4 or ASF file",
        ));
    }
    let script = script(options)?;
    let mut output = Output::create(Path::new(&options.output))?;
    let api = first_api(options);
    let attempt = |api, device, output: &mut Output, skip| {
        let input = (options, chosen.as_ref());
        attempt(input, script.as_ref(), api, device, output, skip)
    };
    let (done, redecoded) = match attempt(api, options.device, &mut output, 0) {
        Err(stopped) if api == Api::Auto && stopped.nvdec_takes_over(output.written) => {
            // `--device` numbers Vulkan's devices; NVDEC takes the first CUDA device.
            let skip = output.written;
            let done = attempt(Api::Nvdec, None, &mut output, skip).map_err(|s| s.failure)?;
            (done, skip)
        }
        Err(stopped) if stopped.discard_output => {
            output.discard();
            return Err(stopped.failure);
        }
        other => (other.map_err(|s| s.failure)?, 0),
    };
    output.flush()?;
    let passed = script.as_ref().map(|s| s.passed.get());
    Ok(summary::summary(
        &done,
        &options.wanted,
        &output,
        (redecoded, passed),
        started,
    ))
}

/// Whether `a` and `b` name the same file.
pub(crate) fn same_file(a: &OsString, b: &OsString) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// The subtitles to burn in, as the options name them, with their offset. Where the video is
/// read from a file and the subtitles come from the same file, they're timed from the video
/// stream decoded; from another file, from that file's own video, as for an elementary stream.
fn script(options: &Options) -> Result<Option<burn::Script>, Failure> {
    let Some(file) = &options.subtitles else {
        return Ok(None);
    };
    let limits = Limits::default();
    let video = if same_file(file, &options.input) {
        let chosen = container::choose(&options.input, options.video_stream, &limits)?;
        chosen.map(|c| c.index).or(options.video_stream)
    } else if container::sniffed(&options.input) {
        // `--video-stream` names the input's stream, not one of the subtitles' file.
        None
    } else {
        options.video_stream
    };
    let streams = burn::Streams {
        subtitles: options.subtitle_stream,
        video,
    };
    let mut script = burn::Script::read_stream(file, streams, options.fonts.as_ref(), &limits)?;
    crate::cut::whole(&crate::open(file)?, &limits)?;
    script.offset_ns = options.subtitle_offset_ns.unwrap_or(0);
    Ok(Some(script))
}

/// The interface to decode through first: as `--api` says, but Vulkan Video for `auto` where
/// pictures are processed, as only its decoders process them.
fn first_api(options: &Options) -> Api {
    match options.api {
        Api::Auto if options.wanted.any() => Api::Vulkan,
        api => api,
    }
}

/// The exit status and message when Vulkan can't be opened.
fn no_gpu(e: EncodeError) -> Failure {
    Failure::new(4, e.to_string())
}

/// The exit status and message for a decoding error.
pub(crate) fn failure(e: DecodeError) -> Failure {
    let code = match e {
        DecodeError::NoVulkan(_) | DecodeError::Unsupported(_) => 4,
        DecodeError::Write(_) => 1,
        DecodeError::Vulkan(..)
        | DecodeError::Failed(_)
        | DecodeError::Limit(_)
        | DecodeError::Timeout
        | DecodeError::Internal(_) => 5,
    };
    Failure::new(code, e.to_string())
}

#[cfg(test)]
mod tests;
