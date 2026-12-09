//! `pieria nvenc-encode IN OUT --width W --height H [...]`: encodes raw 4:2:0 pictures to an
//! H.264 Annex B file with NVIDIA's NVENC, and prints a summary as one line of JSON
//! (`docs/decisions/nvenc.md`). It's a measuring tool for comparing NVENC with the Vulkan Video
//! encoder on the same GPU, not yet a job Melete runs.
//!
//! Exit status 4 means there's no NVENC to use (no NVIDIA driver, no CUDA device, or a driver
//! older than Pieria's NVENC API); 5 that the driver refused or failed; 3 that the input
//! couldn't be read or ends inside a picture; 1 that the output couldn't be written.

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::time::{Duration, Instant};

use pieria_core::Limits;
use pieria_nvenc::{Packet, RateControl, Settings, Tuning, nv12_from_yuv420p};
use serde::Serialize;

use crate::{Failure, USAGE, open, print_json};

/// The command's options.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Options {
    input: OsString,
    output: OsString,
    planar: bool,
    frames: Option<u64>,
    settings: Settings,
}

/// What is printed.
#[derive(Debug, Serialize)]
struct Summary {
    encoder: &'static str,
    codec: &'static str,
    width: u32,
    height: u32,
    frame_rate: [u32; 2],
    rate_control: &'static str,
    qp: Option<u8>,
    bitrate: Option<u64>,
    gop: u32,
    preset: String,
    tuning: &'static str,
    lookahead: u8,
    adaptive_quantisation: bool,
    frames: u64,
    segments: u64,
    bytes: u64,
    wall_seconds: f64,
    encode_seconds: f64,
}

/// Reads the options after `nvenc-encode`, or `None` if they aren't understood.
pub(crate) fn options(args: &[OsString]) -> Option<Options> {
    let [input, output, rest @ ..] = args else {
        return None;
    };
    let mut rest = rest;
    let mut settings = Settings {
        width: 0,
        height: 0,
        frame_rate: [30, 1],
        rate_control: RateControl::ConstantQp(23),
        gop: 60,
        preset: 4,
        tuning: Tuning::HighQuality,
        lookahead: 0,
        adaptive_quantisation: false,
    };
    let (mut planar, mut frames) = (false, None);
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
        let kbps = |v: &str| v.parse::<u64>().ok().and_then(|k| k.checked_mul(1000));
        match flag.to_str()? {
            "--width" => settings.width = value.parse().ok()?,
            "--height" => settings.height = value.parse().ok()?,
            "--format" => planar = format(value)?,
            "--fps" => settings.frame_rate = frame_rate(value)?,
            "--gop" => settings.gop = value.parse().ok()?,
            "--qp" => settings.rate_control = RateControl::ConstantQp(value.parse().ok()?),
            "--cbr" => settings.rate_control = RateControl::Cbr(kbps(value)?),
            "--vbr" => settings.rate_control = RateControl::Vbr(kbps(value)?),
            "--preset" => settings.preset = value.strip_prefix('p')?.parse().ok()?,
            "--tuning" => settings.tuning = tuning(value)?,
            "--lookahead" => settings.lookahead = value.parse().ok()?,
            "--frames" => frames = Some(value.parse().ok()?),
            _ => return None,
        }
        rest = more;
    }
    Some(Options {
        input: input.clone(),
        output: output.clone(),
        planar,
        frames,
        settings,
    })
}

fn format(value: &str) -> Option<bool> {
    match value {
        "nv12" => Some(false),
        "yuv420p" => Some(true),
        _ => None,
    }
}

fn frame_rate(value: &str) -> Option<[u32; 2]> {
    let (num, den) = value.split_once('/').unwrap_or((value, "1"));
    Some([num.parse().ok()?, den.parse().ok()?])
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
    let settings = options.settings;
    settings.check().map_err(|e| refused(&e))?;
    let limits = Limits::default();
    let mut input = BufReader::new(open(&options.input)?);
    let mut encoder = pieria_nvenc::open(settings, &limits).map_err(|e| refused(&e))?;
    let file = File::create(&options.output).map_err(|e| write_failed(&e))?;
    let mut output = BufWriter::new(file);
    let size = usize::try_from(settings.frame_bytes()).unwrap_or(usize::MAX);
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
        let picture = if options.planar {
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
    let (qp, bitrate) = match settings.rate_control {
        RateControl::ConstantQp(qp) => (Some(qp), None),
        RateControl::Cbr(rate) | RateControl::Vbr(rate) => (None, Some(rate)),
    };
    print_json(&Summary {
        encoder: "nvenc",
        codec: "h264",
        width: settings.width,
        height: settings.height,
        frame_rate: settings.frame_rate,
        rate_control: settings.rate_control.name(),
        qp,
        bitrate,
        gop: settings.gop,
        preset: format!("p{}", settings.preset),
        tuning: settings.tuning.name(),
        lookahead: settings.lookahead,
        adaptive_quantisation: settings.adaptive_quantisation,
        frames,
        segments,
        bytes,
        wall_seconds: started.elapsed().as_secs_f64(),
        encode_seconds: encoding.as_secs_f64(),
    })
}

#[cfg(test)]
mod tests;
