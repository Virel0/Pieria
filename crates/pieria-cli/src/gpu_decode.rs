//! `pieria gpu-decode IN -o OUT [--device N] [--api auto|vulkan|vaapi|nvdec]`: decodes an H.264
//! or H.265 Annex B byte stream, or an AV1 stream, on a GPU through Vulkan Video, VA-API or
//! NVIDIA's NVDEC and writes the pictures in output order, cropped as the stream says, then
//! prints a summary as one line of JSON, which names the interface that finished (`api`).
//!
//! The pictures are raw, one after another: NV12 at 8 bits (each picture's luma plane, then its
//! Cb and Cr samples interleaved at half size), P010 at 10 bits (the same, each sample in the
//! top ten bits of two little-endian bytes). An output named `*.y4m` gets a YUV4MPEG2 stream
//! instead, with planar samples (`C420mpeg2`, or `C420p10` at 10 bits).
//!
//! The stream is AV1 when the input is named `*.obu` or `*.av1` (OBUs in the low overhead
//! bitstream format) or `*.ivf` (IVF), or begins as one of those does ([`av1::container`]). It is
//! H.265 when the input is named `*.h265`, `*.265`, `*.hevc` or `*.hvc`, H.264 when named
//! `*.h264`, `*.264`, `*.avc` or `*.jsv`, and otherwise as its first NAL unit says
//! ([`codec_of`]). AV1 frames are written as decoded, without film grain; the summary counts
//! those that had some (`grain_left_out`). The device is the first that decodes the stream,
//! unless `--device` names one (in the order `pieria gpu` lists them: Vulkan's devices, or with
//! `--api vaapi` its render nodes). Exit status 4 means no GPU here decodes the stream: its
//! profile, format or a coding tool isn't one the GPU path takes, or no device offers it.
//!
//! `--api` chooses the interface ([`nvdec::chosen`], [`vaapi::chosen`]): `vulkan` alone,
//! `vaapi` alone for H.264 and H.265, or `nvdec` alone for AV1 on the CUDA device `--device`
//! numbers (0 by default). Without it, or with `auto`, an H.264 or H.265 stream with no
//! `--device` goes through VA-API where no Vulkan device offers the codec's decoding and a VA-API
//! driver does, chosen before decoding starts; any other stream goes through Vulkan Video, and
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
//! Video's decoders process pictures so far: with any of these, `auto` means `vulkan`, so
//! neither VA-API nor NVDEC is chosen or takes over, and `--api vaapi` or `nvdec` is refused.
//!
//! `--subtitles FILE` burns subtitles into each picture after that processing, on the GPU, drawn
//! with the fonts in `--fonts DIR` ([`burn`]); it processes pictures too, so the same holds.
//! FILE is a subtitle file, or a Matroska or WebM file (the one the stream came from), whose
//! subtitle stream `--subtitle-stream N` picks, text or pictures, with its attached fonts.
//! A stream whose headers give no frame rate (and, for AV1 in IVF, no timestamps) can't have
//! subtitles burned in, nor can PQ or HLG pictures that aren't tone-mapped (exit status 4).

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read};
use std::path::Path;
use std::time::{Duration, Instant};

use pieria_core::Limits;
use pieria_gpu::decode::{Codec, DecodeError, Format, Frame, Stats};
use pieria_gpu::encode::EncodeError;
use serde::Serialize;

use crate::{Failure, USAGE, open, print_json};

mod av1;
mod burn;
mod decoder;
mod nvdec;
mod process;
mod run;
mod summary;
mod vaapi;
mod y4m;

use decoder::Decoder;
use run::{Output, Stopped};

pub(crate) use nvdec::Api;

/// How much of the input is read at a time.
const CHUNK: usize = 1 << 20;

/// What the command was asked to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Options {
    pub(crate) input: OsString,
    pub(crate) output: OsString,
    pub(crate) device: Option<usize>,
    pub(crate) api: Api,
    /// What to do to the pictures on the GPU before they're written.
    pub(crate) wanted: process::Wanted,
    /// The subtitles to burn in (`--subtitles`), the stream of them in a Matroska file
    /// (`--subtitle-stream`), and the folder of fonts to draw them with (`--fonts`).
    pub(crate) subtitles: Option<OsString>,
    pub(crate) subtitle_stream: Option<usize>,
    pub(crate) fonts: Option<OsString>,
}

/// The summary printed when the decode is done.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Summary {
    /// `vulkan`, `vaapi` or `nvdec`.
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
}

/// Runs the command on its arguments (those after `gpu-decode`).
pub(crate) fn run(args: &[OsString]) -> Result<(), Failure> {
    let options = options(args).ok_or_else(|| Failure::new(2, USAGE.trim_end()))?;
    let summary = decode(&options)?;
    print_json(&summary)
}

/// Reads the arguments, or `None` where they aren't understood.
pub(crate) fn options(args: &[OsString]) -> Option<Options> {
    let [input, flags @ ..] = args else {
        return None;
    };
    let mut output = None;
    let mut device = None;
    let mut api = Api::Auto;
    let mut wanted = process::Wanted::default();
    let (mut subtitles, mut subtitle_stream, mut fonts) = (None, None, None);
    for pair in flags.chunks(2) {
        let [flag, value] = pair else { return None };
        match flag.to_str()? {
            "-o" => output = Some(value.clone()),
            "--subtitles" => subtitles = Some(value.clone()),
            "--fonts" => fonts = Some(value.clone()),
            "--subtitle-stream" => subtitle_stream = Some(value.to_str()?.parse().ok()?),
            "--device" => device = Some(value.to_str()?.parse().ok()?),
            "--api" => api = Api::named(value.to_str()?)?,
            other => {
                if !wanted.take(other, value.to_str()?)? {
                    return None;
                }
            }
        }
    }
    // Fonts and a stream are for subtitles only.
    if (fonts.is_some() || subtitle_stream.is_some()) && subtitles.is_none() {
        return None;
    }
    wanted.burn = subtitles.is_some();
    // Only Vulkan Video's decoders process pictures.
    if wanted.any() && matches!(api, Api::Vaapi | Api::Nvdec) {
        return None;
    }
    Some(Options {
        input: input.clone(),
        output: output?,
        device,
        api,
        wanted,
        subtitles,
        subtitle_stream,
        fonts,
    })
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
/// lowest sub-layer, as H.265 streams begin, else H.264. As H.264 headers those first bytes are
/// units no H.264 stream begins with (an SEI message marked as a reference, an unspecified
/// type, a data partition), so the two don't mix up.
pub(crate) fn codec_of(input: &OsStr, first: Option<&[u8]>) -> Codec {
    let extension = Path::new(input)
        .extension()
        .and_then(OsStr::to_str)
        .map(str::to_ascii_lowercase);
    match extension.as_deref() {
        Some("h265" | "265" | "hevc" | "hvc") => return Codec::H265,
        Some("h264" | "264" | "avc" | "jsv") => return Codec::H264,
        _ => {}
    }
    match first {
        Some([0x40 | 0x42 | 0x44 | 0x46 | 0x4E, 0x01, ..]) => Codec::H265,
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
type Sink<'a> = dyn FnMut(&Frame<'_>) -> io::Result<()> + 'a;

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
        Input::Av1(_) => Codec::Av1,
        Input::Nal(_) => codec_of(name, first.as_deref()),
    };
    Ok((units, first, codec))
}

/// Decodes the input as the options say: through the interface `--api` names, or as Pieria
/// chooses, through VA-API or Vulkan Video, with NVDEC taking AV1 over where Vulkan Video can't
/// decode it or stops partway ([`run`]). With processing asked for, only Vulkan Video.
fn decode(options: &Options) -> Result<Summary, Failure> {
    let started = Instant::now();
    let script = match &options.subtitles {
        Some(file) => Some(burn::Script::read_stream(
            file,
            options.subtitle_stream,
            options.fonts.as_ref(),
            &Limits::default(),
        )?),
        None => None,
    };
    let mut output = Output::create(Path::new(&options.output))?;
    let api = first_api(options);
    let attempt = |api, device, output: &mut Output, skip| {
        attempt(options, script.as_ref(), api, device, output, skip)
    };
    let (done, redecoded) = match attempt(api, options.device, &mut output, 0) {
        Err(stopped) if api == Api::Auto && stopped.nvdec_takes_over(output.written) => {
            // `--device` numbers Vulkan's devices; NVDEC takes the first CUDA device.
            let skip = output.written;
            let done = attempt(Api::Nvdec, None, &mut output, skip).map_err(|s| s.failure)?;
            (done, skip)
        }
        other => (other.map_err(|s| s.failure)?, 0),
    };
    output.flush()?;
    Ok(summary::summary(
        &done,
        &options.wanted,
        &output,
        redecoded,
        started,
    ))
}

/// The interface to decode through first: as `--api` says, but Vulkan Video for `auto` where
/// pictures are processed, as only its decoders process them.
fn first_api(options: &Options) -> Api {
    match options.api {
        Api::Auto if options.wanted.any() => Api::Vulkan,
        api => api,
    }
}

/// What one decoder did: the stream's format and what it held, its device, the frames it put
/// out (those passed over included), its setup and decoding time, and its time in the picture
/// shader.
struct Attempt {
    api: &'static str,
    format: Format,
    stats: Stats,
    device: String,
    produced: u64,
    setup: Duration,
    decode: f64,
    shader: Option<f64>,
}

/// Decodes the input through `api` on `device` into `output`, passing over the first `skip`
/// frames, with `script` burned in if given.
fn attempt(
    options: &Options,
    script: Option<&burn::Script>,
    api: Api,
    device: Option<usize>,
    output: &mut Output,
    skip: u64,
) -> Result<Attempt, Stopped> {
    let limits = Limits::default();
    let (mut units, first, codec) = open_input(&options.input, &limits)?;
    let (mut gpu, mut va) = (None, None);
    let mut decoder = nvdec::open_decoder(&mut gpu, &mut va, api, codec, device, &limits)?;
    let (mut reading, writing) = (Duration::ZERO, output.writing);
    let decoding = Instant::now();
    let stamps = match &units {
        Input::Av1(units) => Some(units.stamps.clone()),
        Input::Nal(_) => None,
    };
    let mut next = || {
        let start = Instant::now();
        let unit = units.next_unit().map_err(read_failure);
        reading += start.elapsed();
        unit
    };
    let mut sink = |frame: &Frame<'_>| output.write(frame);
    let mut following =
        decoder::Following::new(&mut decoder, &options.wanted, codec, script, stamps);
    let produced = run::feed(&mut following, first, &mut next, skip, &mut sink)?;
    let spent = decoding.elapsed();
    let format = decoder
        .format()
        .ok_or_else(|| Failure::new(5, "the input holds no picture to decode"))?;
    let setup = decoder.setup_time();
    let decode = spent
        .saturating_sub(reading)
        .saturating_sub(output.writing.saturating_sub(writing))
        .saturating_sub(setup)
        .as_secs_f64();
    Ok(Attempt {
        api: decoder.api(),
        format,
        stats: decoder.stats(),
        device: decoder.device_name().unwrap_or_default().to_owned(),
        produced,
        setup,
        decode,
        shader: decoder.shader_time().map(|t| t.as_secs_f64()),
    })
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
