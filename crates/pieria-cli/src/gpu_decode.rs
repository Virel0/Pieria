//! `pieria gpu-decode IN -o OUT [--device N]`: decodes an H.264 or H.265 Annex B byte stream,
//! or an AV1 stream, on a GPU through Vulkan Video and writes the pictures in output order,
//! cropped as the stream says, then prints a summary as one line of JSON.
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
//! those that had some (`grain_left_out`). The device is the first that decodes the stream, unless `--device` names one
//! (in the order `pieria gpu` lists them). Exit status 4 means no GPU here decodes the stream:
//! its profile, format or a coding tool isn't one the GPU path takes, or no device offers it.
//!
//! `--scale`, `--filter`, `--depth`, `--matrix` and `--tonemap` put each picture through
//! Pieria's picture shader on the GPU before it's copied out ([`process`]): a new size, a
//! resampling filter (bicubic unless asked), an output bit depth, a change of Y'CbCr matrix,
//! or HDR (PQ or HLG) tone-mapped to SDR BT.709 for an SDR white of 100 cd/m2 (`sdr`) or N.
//! The summary then gives the output's size and the GPU's time in the shader.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, BufRead, BufReader, BufWriter, Read, Write};
use std::path::Path;
use std::time::{Duration, Instant};

use pieria_core::Limits;
use pieria_gpu::decode::{Codec, DecodeError, Format, Frame, Stats};
use pieria_gpu::encode::EncodeError;
use pieria_gpu::{Av1Decoder, Gpu, H264Decoder, HevcDecoder};
use serde::Serialize;

use crate::{Failure, USAGE, open, print_json};

mod av1;
mod process;
mod y4m;

/// How much of the input is read at a time.
const CHUNK: usize = 1 << 20;

/// What the command was asked to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Options {
    pub(crate) input: OsString,
    pub(crate) output: OsString,
    pub(crate) device: Option<usize>,
    /// What to do to the pictures on the GPU before they're written.
    pub(crate) wanted: process::Wanted,
}

/// The summary printed when the decode is done.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Summary {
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
    let mut wanted = process::Wanted::default();
    for pair in flags.chunks(2) {
        let [flag, value] = pair else { return None };
        match flag.to_str()? {
            "-o" => output = Some(value.clone()),
            "--device" => device = Some(value.to_str()?.parse().ok()?),
            other => {
                if !wanted.take(other, value.to_str()?)? {
                    return None;
                }
            }
        }
    }
    Some(Options {
        input: input.clone(),
        output: output?,
        device,
        wanted,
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

/// A decoder of any codec, each a few kilobytes of state.
enum Decoder<'a> {
    H264(Box<H264Decoder<'a>>),
    H265(Box<HevcDecoder<'a>>),
    Av1(Box<Av1Decoder<'a>>),
}

/// Calls the same method on any decoder.
macro_rules! either {
    ($decoder:expr, $d:ident => $call:expr) => {
        match $decoder {
            Decoder::H264($d) => $call,
            Decoder::H265($d) => $call,
            Decoder::Av1($d) => $call,
        }
    };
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

impl Decoder<'_> {
    fn push(&mut self, nal: &[u8], sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        either!(self, d => d.push(nal, sink))
    }
    fn finish(&mut self, sink: &mut Sink<'_>) -> Result<(), DecodeError> {
        either!(self, d => d.finish(sink))
    }
    fn format(&self) -> Option<Format> {
        either!(self, d => d.format())
    }
    fn stats(&self) -> Stats {
        either!(self, d => d.stats())
    }
    fn setup_time(&self) -> Duration {
        either!(self, d => d.setup_time())
    }
    fn device_name(&self) -> Option<&str> {
        either!(self, d => d.device_name())
    }
    fn set_process(&mut self, p: Option<pieria_gpu::picture::Process>) -> Result<(), DecodeError> {
        either!(self, d => d.set_process(p))
    }
    fn shader_time(&self) -> Option<Duration> {
        either!(self, d => d.shader_time())
    }
    /// Takes in what `unit` says of the stream and, with processing wanted, has the pictures
    /// processed as that comes to.
    fn follow(
        &mut self,
        stream: &mut process::Stream,
        wanted: &process::Wanted,
        codec: Codec,
        unit: &[u8],
    ) -> Result<(), Failure> {
        if wanted.any() {
            stream.see(codec, unit, &Limits::default());
            if let Some(p) = stream.process(wanted)? {
                self.set_process(Some(p)).map_err(failure)?;
            }
        }
        Ok(())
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

/// Decodes the input as the options say.
fn decode(options: &Options) -> Result<Summary, Failure> {
    let started = Instant::now();
    let limits = Limits::default();
    let (mut units, first, codec) = open_input(&options.input, &limits)?;
    let gpu = Gpu::open(&limits).map_err(no_gpu)?;
    let mut decoder = match codec {
        Codec::H264 => Decoder::H264(Box::new(gpu.h264_decoder(options.device, &limits))),
        Codec::H265 => Decoder::H265(Box::new(gpu.hevc_decoder(options.device, &limits))),
        Codec::Av1 => Decoder::Av1(Box::new(gpu.av1_decoder(options.device, &limits))),
    };
    let output = File::create(&options.output)
        .map_err(|e| Failure::new(1, format!("can't create the output: {}", e.kind())))?;
    let mut output = BufWriter::with_capacity(CHUNK, output);
    let y4m = Path::new(&options.output)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("y4m"));
    let mut writer = y4m.then(y4m::Writer::new);
    let (mut frames, mut reading, mut writing) = (0u64, Duration::ZERO, Duration::ZERO);
    let mut sink = |frame: &Frame<'_>| -> io::Result<()> {
        let start = Instant::now();
        match writer.as_mut() {
            Some(w) => w.write(&mut output, frame)?,
            None => output.write_all(frame.data)?,
        }
        writing += start.elapsed();
        frames += 1;
        Ok(())
    };
    let decoding = Instant::now();
    let mut next = first;
    let mut stream = process::Stream::default();
    while let Some(unit) = next {
        decoder.follow(&mut stream, &options.wanted, codec, &unit)?;
        decoder.push(&unit, &mut sink).map_err(failure)?;
        let start = Instant::now();
        next = units.next_unit().map_err(read_failure)?;
        reading += start.elapsed();
    }
    decoder.finish(&mut sink).map_err(failure)?;
    let spent = decoding.elapsed();
    output
        .flush()
        .map_err(|e| Failure::new(1, format!("can't write the output: {}", e.kind())))?;
    let format = decoder
        .format()
        .ok_or_else(|| Failure::new(5, "the input holds no picture to decode"))?;
    let setup = decoder.setup_time();
    let decode = spent
        .saturating_sub(reading)
        .saturating_sub(writing)
        .saturating_sub(setup)
        .as_secs_f64();
    let stats = decoder.stats();
    let [_, _, width, height] = format.crop;
    let [output_width, output_height] = options.wanted.scale.unwrap_or([width, height]);
    let output_depth = options.wanted.depth.unwrap_or(format.bit_depth);
    let shader = decoder.shader_time().map(|t| t.as_secs_f64());
    Ok(Summary {
        device: decoder.device_name().unwrap_or_default().to_owned(),
        codec: match format.codec {
            Codec::H264 => "h264",
            Codec::H265 => "hevc",
            Codec::Av1 => "av1",
        },
        profile_idc: format.profile_idc,
        level_idc: format.level_idc,
        width,
        height,
        coded_width: format.coded_extent[0],
        coded_height: format.coded_extent[1],
        interlaced: format.interlaced,
        bit_depth: format.bit_depth,
        output_width,
        output_height,
        pixel_format: match (y4m, output_depth > 8) {
            (false, false) => "nv12",
            (false, true) => "p010",
            (true, false) => "yuv420p",
            (true, true) => "yuv420p10le",
        },
        frames,
        skipped_slices: stats.skipped_slices,
        redundant_slices: stats.redundant_slices,
        dropped_pictures: stats.dropped_pictures,
        skipped_pictures: stats.skipped_pictures,
        missing_references: stats.missing_references,
        grain_left_out: stats.grain_left_out,
        wall_seconds: started.elapsed().as_secs_f64(),
        setup_seconds: setup.as_secs_f64(),
        decode_seconds: decode,
        pictures_per_second: if decode > 0.0 {
            frames as f64 / decode
        } else {
            0.0
        },
        shader_seconds: shader,
        shader_pictures_per_second: shader.filter(|&s| s > 0.0).map(|s| frames as f64 / s),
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
