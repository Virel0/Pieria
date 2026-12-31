//! `pieria nvenc-encode IN OUT --width W --height H --fps N/D --codec h264|h265|av1 [--qp N |
//! --bitrate B [--rate-control cbr|vbr]] [--device N] [--gop N] [--pixel-format
//! nv12|yuv420p|p010] [--preset p1..p7] [--tuning high-quality|low-latency|ultra-low-latency]
//! [--lookahead N] [--aq] [--frames N]`: encodes raw 4:2:0 pictures with NVIDIA's NVENC to an
//! H.264 or H.265 Annex B file, or AV1 OBUs in the low overhead bitstream format, and prints a
//! summary as one line of JSON (`docs/decisions/nvenc.md`, `docs/decisions/nvenc-hevc-av1.md`).
//! It's a measuring tool for comparing NVENC with the Vulkan Video encoder on the same GPU, not
//! yet a job Melete runs.
//!
//! H.265 is Main profile from NV12, or Main 10 from P010 (`--pixel-format p010`, each sample
//! in the top ten bits of two little-endian bytes); AV1 is Main profile, 8-bit from NV12 or
//! 10-bit from P010. AV1's `--qp` is its quantiser index, from 0 to 255; without `--qp` or
//! `--bitrate` AV1 is encoded at 90, about the quality the others get at QP 23.
//!
//! The options and the summary are `pieria gpu-encode`'s, so the two can be compared directly:
//! QP 23 without `--qp` or `--bitrate`; `--bitrate` in bits per second (or with `k` or `M`), VBR
//! unless `--rate-control cbr`; `--gop` two seconds of pictures by default; `encode_seconds` the
//! time spent in the encoder, without reading the input or writing the output. `--device` numbers
//! CUDA devices, not Vulkan's. NVENC has no Vulkan quality level, so `--quality-level` isn't
//! taken; NVIDIA's `--preset` and `--tuning` are, with `--lookahead` and `--aq`, and `--frames`
//! stops after that many pictures.
//!
//! Exit status 4 means there's no NVENC to use (no NVIDIA driver, no such CUDA device, or a
//! driver older than Pieria's NVENC API); 2 settings NVENC can't take; 5 that the driver refused
//! or failed; 3 that the input couldn't be read or ends inside a picture; 1 that the output
//! couldn't be written.

use std::ffi::OsString;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::time::{Duration, Instant};

use pieria_core::Limits;
use pieria_nvenc::{Codec, Packet, RateControl, Settings, Tuning, nv12_from_yuv420p};
use serde::Serialize;

use crate::{Failure, USAGE, open, print_json};

/// The QP used when neither `--qp` nor `--bitrate` is given, as `gpu-encode`'s.
const DEFAULT_QP: u8 = 23;
/// AV1's quantiser index used then: about the quality of H.264's and H.265's QP 23 on NVENC at
/// P4, by luma SSIM (`docs/decisions/nvenc-hevc-av1.md`).
const DEFAULT_AV1_QP: u8 = 90;

/// The command's options.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Options {
    pub(crate) input: OsString,
    pub(crate) output: OsString,
    codec: Codec,
    yuv420p: bool,
    device: u32,
    frames: Option<u64>,
    settings: Settings,
}

/// What is printed: `gpu-encode`'s summary, less what NVENC doesn't have, and NVENC's settings.
#[derive(Debug, Serialize)]
struct Summary {
    encoder: &'static str,
    device: String,
    codec: &'static str,
    profile: &'static str,
    bit_depth: u8,
    width: u32,
    height: u32,
    fps: String,
    tuning: &'static str,
    rate_control: &'static str,
    qp: Option<u8>,
    bitrate: Option<u64>,
    max_bitrate: Option<u64>,
    gop: u32,
    preset: String,
    lookahead: u8,
    adaptive_quantisation: bool,
    segments: u64,
    frames: u64,
    bytes: u64,
    /// The whole command, from loading the driver to the last byte written.
    wall_seconds: f64,
    /// Time spent in the encoder: copying pictures in, encoding and reading them back, with up
    /// to four pictures in flight, without reading the input or writing the output.
    encode_seconds: f64,
    /// Loading the driver, opening the session and its buffers, and the files.
    setup_seconds: f64,
}

/// Reads the options after `nvenc-encode`, or `None` if they aren't understood.
pub(crate) fn options(args: &[OsString]) -> Option<Options> {
    let [input, output, flags @ ..] = args else {
        return None;
    };
    let mut settings = Settings {
        sample_aspect_ratio: None,
        width: 0,
        height: 0,
        frame_rate: [0, 0],
        rate_control: RateControl::ConstantQp(DEFAULT_QP),
        gop: 0,
        preset: 4,
        tuning: Tuning::HighQuality,
        lookahead: 0,
        adaptive_quantisation: false,
    };
    let (mut codec, mut qp, mut bitrate, mut cbr, mut gop) = (None, None, None, None, None);
    let (mut format, mut device, mut frames) = ((false, false), 0, None);
    let mut rest = flags;
    while let [flag, more @ ..] = rest {
        if flag == "--aq" {
            settings.adaptive_quantisation = true;
            rest = more;
            continue;
        }
        let [value, more @ ..] = more else {
            return None;
        };
        let value = value.to_str()?;
        match flag.to_str()? {
            "--width" => settings.width = value.parse().ok()?,
            "--height" => settings.height = value.parse().ok()?,
            "--fps" => settings.frame_rate = fraction(value)?,
            "--codec" => codec = Some(codec_named(value)?),
            "--qp" => qp = Some(value.parse().ok()?),
            "--bitrate" => bitrate = Some(bits_per_second(value)?),
            "--rate-control" => cbr = Some(rate_control(value)?),
            "--device" => device = value.parse().ok()?,
            "--gop" => gop = Some(value.parse().ok()?),
            "--pixel-format" => format = pixel_format(value)?,
            "--preset" => settings.preset = value.strip_prefix('p')?.parse().ok()?,
            "--tuning" => settings.tuning = tuning(value)?,
            "--lookahead" => settings.lookahead = value.parse().ok()?,
            "--frames" => frames = Some(value.parse().ok()?),
            _ => return None,
        }
        rest = more;
    }
    settings.rate_control = match (qp, bitrate, cbr) {
        (Some(_), Some(_), _) | (_, None, Some(_)) => return None,
        (Some(qp), None, None) => RateControl::ConstantQp(qp),
        (None, Some(b), Some(true)) => RateControl::Cbr(b),
        (None, Some(b), _) => RateControl::Vbr(b),
        (None, None, None) if codec == Some(Codec::Av1) => RateControl::ConstantQp(DEFAULT_AV1_QP),
        (None, None, None) => RateControl::ConstantQp(DEFAULT_QP),
    };
    let [num, den] = settings.frame_rate.map(u64::from);
    let two_seconds = u32::try_from((2 * num).div_ceil(den.max(1))).unwrap_or(u32::MAX);
    settings.gop = gop.unwrap_or(two_seconds.max(1));
    let (yuv420p, p010) = format;
    let codec = match (codec?, p010) {
        (Codec::H264, true) => return None,
        (Codec::Hevc, true) => Codec::Hevc10,
        (Codec::Av1, true) => Codec::Av1_10,
        (codec, _) => codec,
    };
    (num > 0).then(|| Options {
        input: input.clone(),
        output: output.clone(),
        codec,
        yuv420p,
        device,
        frames,
        settings,
    })
}

/// `N/D` or `N`, both positive.
fn fraction(value: &str) -> Option<[u32; 2]> {
    let (num, den) = value.split_once('/').unwrap_or((value, "1"));
    let fraction = [num.parse().ok()?, den.parse().ok()?];
    fraction.iter().all(|&v| v > 0).then_some(fraction)
}

/// Bits per second: a number, or a number with `k` (thousands) or `M` (millions) after it.
fn bits_per_second(value: &str) -> Option<u64> {
    let (number, scale) = match value.as_bytes().last()? {
        b'k' => (value.get(..value.len() - 1)?, 1_000),
        b'M' => (value.get(..value.len() - 1)?, 1_000_000),
        _ => (value, 1),
    };
    number.parse::<u64>().ok()?.checked_mul(scale)
}

/// Whether `--rate-control` asks for CBR.
fn rate_control(value: &str) -> Option<bool> {
    match value {
        "cbr" => Some(true),
        "vbr" => Some(false),
        _ => None,
    }
}

/// The codec `--codec` names, at 8 bits.
fn codec_named(value: &str) -> Option<Codec> {
    match value {
        "h264" => Some(Codec::H264),
        "h265" => Some(Codec::Hevc),
        "av1" => Some(Codec::Av1),
        _ => None,
    }
}

/// Whether `--pixel-format` asks for planar `yuv420p`, then whether for 10-bit `p010`.
fn pixel_format(value: &str) -> Option<(bool, bool)> {
    match value {
        "nv12" => Some((false, false)),
        "yuv420p" => Some((true, false)),
        "p010" => Some((false, true)),
        _ => None,
    }
}

fn tuning(value: &str) -> Option<Tuning> {
    [
        Tuning::HighQuality,
        Tuning::LowLatency,
        Tuning::UltraLowLatency,
    ]
    .into_iter()
    .find(|t| t.name() == value)
}

/// The exit status and message for an encoder error.
fn refused(e: &pieria_nvenc::Error) -> Failure {
    let code = match e {
        pieria_nvenc::Error::Settings(_) => 2,
        e if e.unavailable() => 4,
        _ => 5,
    };
    Failure::new(code, e.to_string())
}

fn write_failed(e: &io::Error) -> Failure {
    Failure::new(1, format!("can't write the output: {}", e.kind()))
}

/// Fills `buffer` from `input`: `false` at the end of the input before any byte of it.
fn read_picture(input: &mut impl Read, buffer: &mut [u8]) -> Result<bool, Failure> {
    let mut filled = 0;
    while filled < buffer.len() {
        let rest = buffer.get_mut(filled..).unwrap_or_default();
        match input.read(rest) {
            Ok(0) if filled == 0 => return Ok(false),
            Ok(0) => return Err(Failure::new(3, "the input ends inside a picture")),
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => {
                return Err(Failure::new(
                    3,
                    format!("can't read the file: {}", e.kind()),
                ));
            }
        }
    }
    Ok(true)
}

/// Runs the command.
pub(crate) fn run(args: &[OsString]) -> Result<(), Failure> {
    let started = Instant::now();
    let options = options(args).ok_or_else(|| Failure::new(2, USAGE.trim_end()))?;
    let (settings, codec) = (options.settings, options.codec);
    settings.check_for(codec).map_err(|e| refused(&e))?;
    let limits = Limits::default();
    let mut input = BufReader::new(open(&options.input)?);
    let mut encoder = pieria_nvenc::open_codec(codec, settings, options.device, &limits)
        .map_err(|e| refused(&e))?;
    let file = crate::locked::create(&options.output).map_err(|e| write_failed(&e))?;
    let mut output = BufWriter::new(file);
    let setup = started.elapsed();
    let size = usize::try_from(codec.frame_bytes(&settings)).unwrap_or(usize::MAX);
    let (mut raw, mut nv12) = (vec![0_u8; size], Vec::with_capacity(size));
    let (mut frames, mut segments, mut bytes) = (0_u64, 0_u64, 0_u64);
    let mut encoding = Duration::ZERO;
    let mut packets: Vec<Packet> = Vec::new();
    let mut write = |packets: &mut Vec<Packet>| -> Result<(), Failure> {
        for packet in packets.drain(..) {
            segments += u64::from(packet.idr);
            bytes += packet.bytes.len() as u64;
            output
                .write_all(&packet.bytes)
                .map_err(|e| write_failed(&e))?;
        }
        Ok(())
    };
    while options.frames.is_none_or(|n| frames < n) && read_picture(&mut input, &mut raw)? {
        let picture = if options.yuv420p {
            nv12_from_yuv420p(&raw, settings.width, settings.height, &mut nv12);
            &nv12
        } else {
            &raw
        };
        let start = Instant::now();
        encoder
            .push(picture, &mut packets)
            .map_err(|e| refused(&e))?;
        encoding += start.elapsed();
        frames += 1;
        write(&mut packets)?;
    }
    let start = Instant::now();
    encoder.finish(&mut packets).map_err(|e| refused(&e))?;
    encoding += start.elapsed();
    write(&mut packets)?;
    drop(encoder);
    output.flush().map_err(|e| write_failed(&e))?;
    let (qp, bitrate, max_bitrate) = match settings.rate_control {
        RateControl::ConstantQp(qp) => (Some(qp), None, None),
        RateControl::Cbr(rate) => (None, Some(rate), Some(rate)),
        RateControl::Vbr(rate) => (None, Some(rate), Some(rate.saturating_mul(2))),
    };
    let [num, den] = settings.frame_rate;
    print_json(&Summary {
        encoder: "nvenc",
        device: format!("CUDA device {}", options.device),
        codec: codec.name(),
        profile: codec.profile(),
        bit_depth: codec.bit_depth(),
        width: settings.width,
        height: settings.height,
        fps: format!("{num}/{den}"),
        tuning: settings.tuning.name(),
        rate_control: settings.rate_control.name(),
        qp,
        bitrate,
        max_bitrate,
        gop: settings.gop,
        preset: format!("p{}", settings.preset),
        lookahead: settings.lookahead,
        adaptive_quantisation: settings.adaptive_quantisation,
        segments,
        frames,
        bytes,
        wall_seconds: started.elapsed().as_secs_f64(),
        encode_seconds: encoding.as_secs_f64(),
        setup_seconds: setup.as_secs_f64(),
    })
}

#[cfg(test)]
mod tests;
