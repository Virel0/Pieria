//! `pieria gpu-encode IN OUT --width W --height H --fps N/D --codec h264|h265|av1 [--qp N |
//! --bitrate B [--rate-control cbr|vbr]] [--quality-level L] [--device N] [--gop N]
//! [--pixel-format nv12|yuv420p|p010] [--api vulkan|vaapi]`: encodes raw pictures to H.264,
//! H.265 or AV1 on a GPU through Vulkan Video, or H.264 and H.265 through VA-API with `--api
//! vaapi`, a segment of `--gop` pictures at a time, each starting with an IDR picture (an AV1
//! key frame), and prints a summary as one line of JSON.
//!
//! The input is raw 4:2:0 pictures one after another: 8-bit NV12 (the default) or yuv420p,
//! which is converted to NV12 on the CPU, or, for H.265 Main 10 and 10-bit AV1, 10-bit P010.
//! The output is an Annex B byte stream, or for AV1 OBUs in the low overhead format (an `.obu`
//! file), each temporal unit with its temporal delimiter. For AV1, `--qp` is the quantizer
//! index, 0 to 255, and 90 without `--qp` or `--bitrate`; an AV1 segment holds at most 128
//! pictures (`--gop`). Without
//! `--qp` or `--bitrate`, every picture is encoded at QP 23; `--bitrate` (bits per second, or
//! with a `k` or `M` suffix) uses VBR unless `--rate-control cbr` says otherwise. `--gop`
//! defaults to two seconds of pictures, `--quality-level` to 0 (the driver's default) and the
//! device to the first that can encode the settings. Exit status 4 means no GPU here can.
//!
//! Through VA-API, `--device` numbers the render nodes as `pieria gpu` lists them, and
//! `--quality-level` runs from 1 (the driver's best) to the number of levels the driver offers,
//! 0 leaving it to the driver.

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, BufWriter, Read, Write};
use std::time::{Duration, Instant};

use pieria_core::Limits;
use pieria_gpu::Gpu;
use pieria_gpu::encode::{Codec, EncodeError, RateControl, SegmentStats, Settings};
use serde::Serialize;

use crate::{Failure, USAGE, open, print_json};

mod vaapi;

/// The QP used when neither `--qp` nor `--bitrate` is given.
const DEFAULT_QP: u8 = 23;
/// AV1's quantizer index then, as `nvenc-encode` uses: about the quality the others get at QP
/// 23 (`docs/decisions/nvenc-hevc-av1.md`).
const DEFAULT_AV1_QP: u8 = 90;

/// What the command was asked to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Options {
    pub(crate) input: OsString,
    pub(crate) output: OsString,
    pub(crate) settings: Settings,
    pub(crate) device: Option<usize>,
    pub(crate) yuv420p: bool,
    pub(crate) api: Api,
    /// Whether `--codec h265` was asked for.
    pub(crate) h265: bool,
    /// Whether `--codec av1` was asked for.
    pub(crate) av1: bool,
    /// Whether the pictures are P010, for H.265 Main 10 or 10-bit AV1.
    pub(crate) p010: bool,
}

/// The interface `--api` names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Api {
    /// Vulkan Video, the default.
    Vulkan,
    /// VA-API, on AMD and Intel GPUs.
    Vaapi,
}

/// The summary printed when the encode is done.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Summary {
    pub(crate) api: &'static str,
    pub(crate) device: String,
    pub(crate) codec: &'static str,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) coded_width: u32,
    pub(crate) coded_height: u32,
    pub(crate) fps: String,
    pub(crate) level: String,
    /// The Vulkan driver's tuning mode; none through VA-API.
    pub(crate) tuning: Option<&'static str>,
    /// Through VA-API: who wrote the parameter sets and slice headers, `pieria` or `driver`.
    pub(crate) headers: Option<&'static str>,
    /// Through VA-API: whether the driver encodes through its low-power entrypoint.
    pub(crate) low_power: Option<bool>,
    pub(crate) quality_level: u32,
    pub(crate) rate_control: &'static str,
    pub(crate) qp: Option<u8>,
    pub(crate) bitrate: Option<u64>,
    pub(crate) max_bitrate: Option<u64>,
    pub(crate) gop: u32,
    pub(crate) parameters_overridden: bool,
    pub(crate) segments: u64,
    pub(crate) frames: u64,
    pub(crate) bytes: u64,
    /// The whole command, from opening Vulkan to the last byte written.
    pub(crate) wall_seconds: f64,
    /// The time spent in the encoder less reading pictures and writing the output. Up to four
    /// pictures are in flight, so the GPU also works while the next ones are read: this is the
    /// time the encoder held the run up, not the time the GPU was busy.
    pub(crate) encode_seconds: f64,
    /// Opening Vulkan, the device, the session and its resources.
    pub(crate) setup_seconds: f64,
}

/// Runs the command on its arguments (those after `gpu-encode`).
pub(crate) fn run(args: &[OsString]) -> Result<(), Failure> {
    let options = options(args).ok_or_else(|| Failure::new(2, USAGE.trim_end()))?;
    let summary = encode(&options)?;
    print_json(&summary)
}

/// Reads the arguments, or `None` where they aren't understood.
pub(crate) fn options(args: &[OsString]) -> Option<Options> {
    let [input, output, flags @ ..] = args else {
        return None;
    };
    let mut width = None;
    let mut height = None;
    let mut fps = None;
    let mut codec = None;
    let mut p010 = false;
    let mut qp = None;
    let mut bitrate = None;
    let mut cbr = None;
    let mut quality_level = 0;
    let mut device = None;
    let mut gop = None;
    let mut yuv420p = false;
    let mut api = Api::Vulkan;
    for pair in flags.chunks(2) {
        let [flag, value] = pair else { return None };
        let value = value.to_str()?;
        match flag.to_str()? {
            "--width" => width = Some(value.parse().ok()?),
            "--height" => height = Some(value.parse().ok()?),
            "--fps" => fps = Some(fraction(value)?),
            "--codec" if value == "h264" => codec = Some((false, false)),
            "--codec" if value == "h265" => codec = Some((true, false)),
            "--codec" if value == "av1" => codec = Some((false, true)),
            "--qp" => qp = Some(value.parse().ok()?),
            "--bitrate" => bitrate = Some(bits_per_second(value)?),
            "--rate-control" if value == "cbr" => cbr = Some(true),
            "--rate-control" if value == "vbr" => cbr = Some(false),
            "--quality-level" => quality_level = value.parse().ok()?,
            "--device" => device = Some(value.parse().ok()?),
            "--gop" => gop = Some(value.parse().ok()?),
            "--pixel-format" if value == "nv12" => (yuv420p, p010) = (false, false),
            "--pixel-format" if value == "yuv420p" => (yuv420p, p010) = (true, false),
            "--pixel-format" if value == "p010" => (yuv420p, p010) = (false, true),
            "--api" if value == "vulkan" => api = Api::Vulkan,
            "--api" if value == "vaapi" => api = Api::Vaapi,
            _ => return None,
        }
    }
    let frame_rate: [u32; 2] = fps?;
    let (h265, av1) = codec?;
    let rate_control = match (qp, bitrate, cbr) {
        (Some(_), Some(_), _) | (Some(_), None, Some(_)) | (None, None, Some(_)) => return None,
        (Some(qp), None, None) => RateControl::ConstantQp(qp),
        (None, Some(b), Some(true)) => RateControl::Cbr(b),
        (None, Some(b), _) => RateControl::Vbr(b),
        (None, None, None) if av1 => RateControl::ConstantQp(DEFAULT_AV1_QP),
        (None, None, None) => RateControl::ConstantQp(DEFAULT_QP),
    };
    let [num, den] = frame_rate.map(u64::from);
    let two_seconds = u32::try_from((2 * num).div_ceil(den.max(1))).unwrap_or(u32::MAX);
    if p010 && !h265 && !av1 {
        return None;
    }
    Some(Options {
        input: input.clone(),
        output: output.clone(),
        settings: Settings {
            sample_aspect_ratio: None,
            width: width?,
            height: height?,
            frame_rate,
            rate_control,
            quality_level,
            // AV1's segments hold at most 128 pictures (`encode::av1::MOST_FRAMES`).
            gop: gop.unwrap_or(if av1 {
                two_seconds.clamp(1, pieria_gpu::encode::av1::MOST_FRAMES)
            } else {
                two_seconds.max(1)
            }),
        },
        device,
        yuv420p,
        api,
        h265,
        av1,
        p010,
    })
}

/// `N/D` or `N`, both positive.
fn fraction(text: &str) -> Option<[u32; 2]> {
    let (num, den) = text.split_once('/').unwrap_or((text, "1"));
    let fraction = [num.parse().ok()?, den.parse().ok()?];
    fraction.iter().all(|&v| v > 0).then_some(fraction)
}

/// Bits per second: a number, or a number with `k` (thousands) or `M` (millions) after it.
fn bits_per_second(text: &str) -> Option<u64> {
    let (number, scale) = match text.as_bytes().last()? {
        b'k' => (text.get(..text.len() - 1)?, 1_000),
        b'M' => (text.get(..text.len() - 1)?, 1_000_000),
        _ => (text, 1),
    };
    number.parse::<u64>().ok()?.checked_mul(scale)
}

/// Converts a yuv420p picture (three planes) of `width` by `height` to NV12 in `out`: the luma
/// plane as it is, then each Cb sample followed by its Cr sample.
pub(crate) fn yuv420p_to_nv12(picture: &[u8], width: usize, height: usize, out: &mut [u8]) {
    let luma = width * height;
    let chroma = luma / 4;
    let (y, rest) = picture.split_at(luma.min(picture.len()));
    let (cb, cr) = rest.split_at(chroma.min(rest.len()));
    let (out_y, out_c) = out.split_at_mut(luma.min(out.len()));
    out_y.iter_mut().zip(y).for_each(|(to, from)| *to = *from);
    for (([to_b, to_r], &b), &r) in out_c.as_chunks_mut::<2>().0.iter_mut().zip(cb).zip(cr) {
        *to_b = b;
        *to_r = r;
    }
}

/// Encodes the input as the options say.
fn encode(options: &Options) -> Result<Summary, Failure> {
    if options.api == Api::Vaapi {
        return vaapi::encode(options);
    }
    let codec = vulkan_codec(options)?;
    let started = Instant::now();
    let settings = &options.settings;
    let mut input = open(&options.input)?;
    let gpu = Gpu::open(&Limits::default()).map_err(failure)?;
    let mut encoder = gpu
        .encoder(codec, options.device, settings)
        .map_err(failure)?;
    let run = run_segments(options, &mut input, started, &mut |next, out| {
        encoder.encode_segment(next, out).map_err(failure)
    })?;
    let plan = *encoder.plan();
    let (_, overridden) = encoder.parameter_sets();
    let (qp, bitrate) = rate(settings);
    Ok(Summary {
        api: "vulkan",
        device: encoder.device_name().to_owned(),
        codec: codec.name(),
        width: settings.width,
        height: settings.height,
        coded_width: plan.coded_extent[0],
        coded_height: plan.coded_extent[1],
        fps: format!("{}/{}", settings.frame_rate[0], settings.frame_rate[1]),
        level: if codec.is_hevc() {
            format!("{}.{}", plan.level.idc / 30, plan.level.idc % 30 / 3)
        } else if codec.is_av1() {
            format!("{}.{}", 2 + plan.level.idc / 4, plan.level.idc % 4)
        } else {
            format!("{}.{}", plan.level.idc / 10, plan.level.idc % 10)
        },
        tuning: Some(encoder.tuning()),
        headers: None,
        low_power: None,
        quality_level: settings.quality_level,
        rate_control: settings.rate_control.name(),
        qp,
        bitrate,
        max_bitrate: bitrate.map(|_| plan.max_bitrate),
        gop: settings.gop,
        parameters_overridden: overridden,
        segments: run.segments,
        frames: run.frames,
        bytes: run.bytes,
        wall_seconds: started.elapsed().as_secs_f64(),
        encode_seconds: run.encode_seconds,
        setup_seconds: run.setup_seconds,
    })
}

/// The codec the Vulkan encoder is asked for: H.264, H.265 Main, or AV1 at 8 or 10 bits. H.265
/// Main 10 (`--pixel-format p010`) is refused with exit status 4 before anything is opened:
/// Pieria doesn't encode it through Vulkan Video yet (`docs/decisions/vulkan-h265-encode.md`).
pub(crate) fn vulkan_codec(options: &Options) -> Result<Codec, Failure> {
    match (options.h265, options.av1, options.p010) {
        (_, true, false) => Ok(Codec::Av1),
        (_, true, true) => Ok(Codec::Av1_10),
        (false, false, _) => Ok(Codec::H264),
        (true, false, false) => Ok(Codec::Hevc),
        (true, false, true) => Err(Failure::new(
            4,
            "Pieria doesn't encode H.265 Main 10 through Vulkan Video yet: use --api vaapi, \
             or pieria nvenc-encode",
        )),
    }
}

/// The constant QP, or the bitrate, the settings ask for.
fn rate(settings: &Settings) -> (Option<u8>, Option<u64>) {
    match settings.rate_control {
        RateControl::ConstantQp(qp) => (Some(qp), None),
        RateControl::Cbr(b) | RateControl::Vbr(b) => (None, Some(b)),
    }
}

/// What encoding the segments came to.
struct Run {
    segments: u64,
    frames: u64,
    bytes: u64,
    encode_seconds: f64,
    setup_seconds: f64,
}

/// One segment's encode: the pictures `next` reads, written to `out`.
type SegmentFn<'a> = dyn FnMut(
        &mut dyn FnMut(&mut [u8]) -> io::Result<bool>,
        &mut dyn Write,
    ) -> Result<SegmentStats, Failure>
    + 'a;

/// Creates the output and encodes `input` into it a segment at a time with `segment`, until a
/// segment comes up short; `started` is when the command began, for the setup time.
fn run_segments(
    options: &Options,
    input: &mut impl Read,
    started: Instant,
    segment: &mut SegmentFn<'_>,
) -> Result<Run, Failure> {
    let settings = &options.settings;
    let output = File::create(&options.output)
        .map_err(|e| Failure::new(1, format!("can't create the output: {}", e.kind())))?;
    let mut output = Timed::new(BufWriter::new(output));
    let setup = started.elapsed();
    let (width, height) = (settings.width as usize, settings.height as usize);
    let picture_bytes = width * height * 3 / 2 * if options.p010 { 2 } else { 1 };
    let mut raw = vec![0u8; picture_bytes];
    let mut reading = Duration::ZERO;
    let mut next = |picture: &mut [u8]| -> io::Result<bool> {
        let start = Instant::now();
        let target: &mut [u8] = if options.yuv420p { &mut raw } else { picture };
        let complete = read_picture(input, target)?;
        if complete && options.yuv420p {
            yuv420p_to_nv12(&raw, width, height, picture);
        }
        reading += start.elapsed();
        Ok(complete)
    };
    let (mut segments, mut frames, mut bytes) = (0u64, 0u64, 0u64);
    let encoding = Instant::now();
    loop {
        let stats = segment(&mut next, &mut output)?;
        if stats.pictures == 0 {
            break;
        }
        segments += 1;
        frames += u64::from(stats.pictures);
        bytes += stats.bytes;
        if stats.pictures < settings.gop {
            break;
        }
    }
    let encode_seconds = encoding
        .elapsed()
        .saturating_sub(reading)
        .saturating_sub(output.spent);
    output
        .flush()
        .map_err(|e| Failure::new(1, format!("can't write the output: {}", e.kind())))?;
    Ok(Run {
        segments,
        frames,
        bytes,
        encode_seconds: encode_seconds.as_secs_f64(),
        setup_seconds: setup.as_secs_f64(),
    })
}

/// Fills `picture` from `input`: true when it did, false at the end of the input, and an error
/// for input that ends part way through a picture.
fn read_picture(input: &mut impl Read, picture: &mut [u8]) -> io::Result<bool> {
    let mut filled = 0;
    while let Some(rest) = picture.get_mut(filled..).filter(|r| !r.is_empty()) {
        match input.read(rest) {
            Ok(0) if filled == 0 => return Ok(false),
            Ok(0) => return Err(io::Error::from(io::ErrorKind::UnexpectedEof)),
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(true)
}

/// A writer that keeps the time spent writing.
struct Timed<W> {
    inner: W,
    spent: Duration,
}

impl<W> Timed<W> {
    fn new(inner: W) -> Self {
        Self {
            inner,
            spent: Duration::ZERO,
        }
    }
}

impl<W: Write> Write for Timed<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let start = Instant::now();
        let written = self.inner.write(data);
        self.spent += start.elapsed();
        written
    }

    fn flush(&mut self) -> io::Result<()> {
        let start = Instant::now();
        let flushed = self.inner.flush();
        self.spent += start.elapsed();
        flushed
    }
}

/// The exit status and message for an encoding error.
pub(crate) fn failure(e: EncodeError) -> Failure {
    let code = match e {
        EncodeError::Invalid(_) => 2,
        EncodeError::NoVulkan(_) | EncodeError::Unsupported(_) => 4,
        EncodeError::Input(io::ErrorKind::UnexpectedEof) => 5,
        EncodeError::Input(_) => 3,
        EncodeError::Write(_) => 1,
        EncodeError::Vulkan(..)
        | EncodeError::Limit(_)
        | EncodeError::Status(_)
        | EncodeError::Output(_) => 5,
    };
    let message = match e {
        EncodeError::Input(io::ErrorKind::UnexpectedEof) => {
            "the input ends part way through a picture".to_owned()
        }
        e => e.to_string(),
    };
    Failure::new(code, message)
}

#[cfg(test)]
mod tests;
