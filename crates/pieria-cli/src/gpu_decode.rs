//! `pieria gpu-decode IN -o OUT [--device N]`: decodes an H.264 Annex B byte stream on a GPU
//! through Vulkan Video and writes the pictures in output order as raw NV12 (each picture's
//! luma plane, then its Cb and Cr samples interleaved at half size, cropped as the stream says,
//! one picture after another), then prints a summary as one line of JSON.
//!
//! The device is the first that decodes the stream, unless `--device` names one (in the order
//! `pieria gpu` lists them). Exit status 4 means no GPU here decodes the stream: its profile,
//! format or a coding tool isn't one the GPU path takes, or no device offers it.

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, BufWriter, Read, Write};
use std::time::{Duration, Instant};

use pieria_core::Limits;
use pieria_gpu::Gpu;
use pieria_gpu::decode::{DecodeError, Frame};
use pieria_gpu::encode::EncodeError;
use serde::Serialize;

use crate::{Failure, USAGE, open, print_json};

/// How much of the input is read at a time.
const CHUNK: usize = 1 << 20;

/// What the command was asked to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Options {
    pub(crate) input: OsString,
    pub(crate) output: OsString,
    pub(crate) device: Option<usize>,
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
    pub(crate) pixel_format: &'static str,
    pub(crate) frames: u64,
    pub(crate) skipped_slices: u64,
    pub(crate) redundant_slices: u64,
    pub(crate) dropped_pictures: u64,
    pub(crate) missing_references: u64,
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
    for pair in flags.chunks(2) {
        let [flag, value] = pair else { return None };
        match flag.to_str()? {
            "-o" => output = Some(value.clone()),
            "--device" => device = Some(value.to_str()?.parse().ok()?),
            _ => return None,
        }
    }
    Some(Options {
        input: input.clone(),
        output: output?,
        device,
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

/// Decodes the input as the options say.
fn decode(options: &Options) -> Result<Summary, Failure> {
    let started = Instant::now();
    let limits = Limits::default();
    let mut units = Units::new(open(&options.input)?, &limits);
    let gpu = Gpu::open(&limits).map_err(no_gpu)?;
    let mut decoder = gpu.h264_decoder(options.device, &limits);
    let output = File::create(&options.output)
        .map_err(|e| Failure::new(1, format!("can't create the output: {}", e.kind())))?;
    let mut output = BufWriter::with_capacity(CHUNK, output);
    let (mut frames, mut reading, mut writing) = (0u64, Duration::ZERO, Duration::ZERO);
    let mut sink = |frame: &Frame<'_>| -> io::Result<()> {
        let start = Instant::now();
        output.write_all(frame.data)?;
        writing += start.elapsed();
        frames += 1;
        Ok(())
    };
    let decoding = Instant::now();
    loop {
        let start = Instant::now();
        let unit = units
            .next_unit()
            .map_err(|e| Failure::new(3, format!("can't read the input: {}", e.kind())))?;
        reading += start.elapsed();
        match unit {
            Some(unit) => decoder.push(&unit, &mut sink).map_err(failure)?,
            None => break,
        }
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
    Ok(Summary {
        device: decoder.device_name().unwrap_or_default().to_owned(),
        codec: "h264",
        profile_idc: format.profile_idc,
        level_idc: format.level_idc,
        width,
        height,
        coded_width: format.coded_extent[0],
        coded_height: format.coded_extent[1],
        interlaced: format.interlaced,
        pixel_format: "nv12",
        frames,
        skipped_slices: stats.skipped_slices,
        redundant_slices: stats.redundant_slices,
        dropped_pictures: stats.dropped_pictures,
        missing_references: stats.missing_references,
        wall_seconds: started.elapsed().as_secs_f64(),
        setup_seconds: setup.as_secs_f64(),
        decode_seconds: decode,
        pictures_per_second: if decode > 0.0 {
            frames as f64 / decode
        } else {
            0.0
        },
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
        | DecodeError::Limit(_)
        | DecodeError::Timeout
        | DecodeError::Internal(_) => 5,
    };
    Failure::new(code, e.to_string())
}

#[cfg(test)]
mod tests;
