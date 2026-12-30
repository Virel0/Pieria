//! `pieria decode IN -o OUT [--threads N]`: decodes MPEG-1, MPEG-2 or H.264 video on the processor to
//! raw pictures in display order, then prints a summary as one line of JSON.
//!
//! An input named `*.h264`, `*.264`, `*.avc` or `*.jsv`, or whose first start code leads to an
//! H.264 NAL unit, is an H.264 Annex B byte stream, its pictures decoded on threads ([`h264`]):
//! the Constrained Baseline, Baseline, Main and High profiles at 4:2:0 and 8 bits, in frames,
//! MBAFF frames and field pictures (a frame's fields written woven as one frame); anything else
//! exits with status 4. Its frames are written once each, in output
//! order, as raw planes; YUV4MPEG2 output is refused for it. The rest of this text is MPEG-1's and
//! MPEG-2's.
//!
//! The input is a video elementary stream of either, or a transport stream whose first such
//! stream (stream type 1 or 2) is decoded. The output is each frame's displayed part, its Y,
//! Cb and Cr planes one after another, 8 bits a sample, 4:2:0 or 4:2:2 as the stream codes it;
//! an output named `*.y4m` gets a YUV4MPEG2 stream instead, its header giving the size, frame
//! rate, field order, sample aspect ratio and chroma siting, and, where the stream describes
//! them, its colour primaries, transfer and matrix as `XCOLORPRIMARIES`, `XCOLORTRC` and
//! `XCOLORMATRIX` (ITU-T H.273 numbers), which the summary also gives.
//!
//! Frames go out at the stream's frame rate, as a display shows them: a frame whose
//! `repeat_first_field` lasts three field periods, so each frame is written once for every
//! frame period that starts while it is shown; in a progressive sequence such a frame is
//! written two or three times, as `top_field_first` says (H.262 6.3.10, 7.12). Without
//! `--threads` the decoding takes as many threads as the machine has cores free.

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, BufWriter, Read};
use std::ops::ControlFlow;
use std::time::Instant;

use pieria_core::{Limits, Threads};
use pieria_mpeg2::{ChromaFormat, Decoder, Picture, Sequence, decode_threaded};
use serde::Serialize;

use crate::{Failure, USAGE, failure, open, print_json};

mod h264;
mod y4m;

use y4m::Output;

/// How much of an elementary stream is read at a time.
const CHUNK: usize = 1 << 20;

/// The transport stream types of MPEG-1 and MPEG-2 video (ITU-T H.222.0, table 2-34).
const MPEG_VIDEO: [u8; 2] = [0x01, 0x02];

/// What the command was asked to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Options {
    pub(crate) input: OsString,
    pub(crate) output: OsString,
    pub(crate) threads: Option<Threads>,
}

/// The summary printed when the decode is done.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Summary {
    pub(crate) codec: &'static str,
    pub(crate) profile_and_level: u8,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) chroma: &'static str,
    pub(crate) progressive_sequence: bool,
    pub(crate) frame_rate: Option<(u32, u32)>,
    pub(crate) sample_aspect_ratio: Option<(u32, u32)>,
    pub(crate) colour_primaries: Option<u8>,
    pub(crate) transfer_characteristics: Option<u8>,
    pub(crate) matrix_coefficients: Option<u8>,
    /// Frames decoded, each once.
    pub(crate) frames: u64,
    /// Frames written, repeats included.
    pub(crate) frames_written: u64,
    pub(crate) pictures: u64,
    pub(crate) skipped_pictures: u64,
    pub(crate) broken_link_pictures: u64,
    pub(crate) damaged_slices: u64,
    pub(crate) concealed_macroblocks: u64,
    pub(crate) threads: usize,
    pub(crate) wall_seconds: f64,
}

/// Runs the command on its arguments (those after `decode`).
pub(crate) fn run(args: &[OsString]) -> Result<(), Failure> {
    let options = options(args).ok_or_else(|| Failure::new(2, USAGE.trim_end()))?;
    if h264::is_h264(&options.input) {
        return print_json(&h264::decode(
            &options.input,
            &options.output,
            options.threads,
        )?);
    }
    let summary = decode(&options)?;
    print_json(&summary)
}

/// Reads the arguments, or `None` where they aren't understood.
pub(crate) fn options(args: &[OsString]) -> Option<Options> {
    let [input, flags @ ..] = args else {
        return None;
    };
    let mut output = None;
    let mut threads = None;
    for pair in flags.chunks(2) {
        let [flag, value] = pair else { return None };
        match flag.to_str()? {
            "-o" => output = Some(value.clone()),
            "--threads" => {
                let n: usize = value.to_str()?.parse().ok()?;
                threads = (n > 0).then(|| Threads::new(n));
                threads?;
            }
            _ => return None,
        }
    }
    Some(Options {
        input: input.clone(),
        output: output?,
        threads,
    })
}

/// Decodes the input into the output and sums up what happened.
fn decode(options: &Options) -> Result<Summary, Failure> {
    let started = Instant::now();
    let limits = Limits::default();
    let threads = options.threads.unwrap_or_else(crate::locked::free_threads);
    let file = open(&options.input)?;
    let out = crate::locked::create(&options.output)
        .map_err(|e| Failure::new(1, format!("can't create the output: {}", e.kind())))?;
    let y4m = std::path::Path::new(&options.output)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("y4m"));
    let mut output = Output::new(BufWriter::with_capacity(CHUNK, out), y4m);
    let transport = pieria_ts::read(&file, &limits).ok();
    let (result, stats, sequence) = decode_threaded(threads, limits, |d| {
        let result = match &transport {
            Some(ts) => transport_stream(&file, ts, d, &mut output, &limits),
            None => elementary(&file, d, &mut output),
        };
        (result, d.stats(), d.sequence().copied())
    })
    .map_err(failure)?;
    result?;
    output.finish()?;
    let s = sequence
        .ok_or_else(|| Failure::new(5, "no MPEG-1 or MPEG-2 video sequence in the input"))?;
    Ok(summary(&s, stats, output.written(), threads, started))
}

/// Decodes an elementary stream read from `file`.
fn elementary(mut file: &File, d: &mut Decoder, output: &mut Output) -> Result<(), Failure> {
    let mut buffer = vec![0; CHUNK];
    loop {
        let n = file
            .read(&mut buffer)
            .map_err(|e| Failure::new(3, format!("can't read the file: {}", e.kind())))?;
        let Some(data) = buffer.get(..n).filter(|d| !d.is_empty()) else {
            break;
        };
        d.push(data, &mut |p| output.frame(p)).map_err(failure)?;
        output.check()?;
    }
    d.finish(&mut |p| output.frame(p)).map_err(failure)?;
    output.check()
}

/// Decodes the first MPEG-1 or MPEG-2 video stream of a transport stream.
fn transport_stream(
    file: &File,
    ts: &pieria_ts::TransportStream,
    d: &mut Decoder,
    output: &mut Output,
    limits: &Limits,
) -> Result<(), Failure> {
    let pid = ts
        .programs
        .iter()
        .flat_map(|p| p.streams.iter())
        .find(|s| MPEG_VIDEO.contains(&s.stream_type))
        .map(|s| s.pid)
        .ok_or_else(|| {
            Failure::new(
                4,
                "no MPEG-1 or MPEG-2 video stream in the transport stream",
            )
        })?;
    let mut stopped = None;
    pieria_ts::each_payload(file, ts, pid, limits, |payload| {
        let pushed = d.push(&payload.data, &mut |p| output.frame(p));
        match pushed.map_err(failure).and_then(|()| output.check()) {
            Ok(()) => Ok(ControlFlow::Continue(())),
            Err(f) => {
                stopped = Some(f);
                Ok(ControlFlow::Break(()))
            }
        }
    })
    .map_err(failure)?;
    if let Some(f) = stopped {
        return Err(f);
    }
    d.finish(&mut |p| output.frame(p)).map_err(failure)?;
    output.check()
}

/// The summary of a decode.
fn summary(
    s: &Sequence,
    stats: pieria_mpeg2::Stats,
    written: u64,
    threads: Threads,
    started: Instant,
) -> Summary {
    Summary {
        codec: if s.mpeg1 { "mpeg1video" } else { "mpeg2video" },
        profile_and_level: s.profile_and_level,
        width: s.width,
        height: s.height,
        chroma: match s.chroma {
            ChromaFormat::Yuv420 => "4:2:0",
            ChromaFormat::Yuv422 => "4:2:2",
        },
        progressive_sequence: s.progressive,
        frame_rate: s.frame_rate(),
        sample_aspect_ratio: s.sample_aspect_ratio(),
        colour_primaries: s.colour.map(|c| c.primaries),
        transfer_characteristics: s.colour.map(|c| c.transfer),
        matrix_coefficients: s.colour.map(|c| c.matrix),
        frames: stats.frames,
        frames_written: written,
        pictures: stats.pictures,
        skipped_pictures: stats.skipped,
        broken_link_pictures: stats.broken_link,
        damaged_slices: stats.damaged_slices,
        concealed_macroblocks: stats.concealed,
        threads: threads.get(),
        wall_seconds: started.elapsed().as_secs_f64(),
    }
}

/// How many times a frame is written, and how many field periods it is shown for, given how
/// many came before it: once for each frame period, two fields long, that starts while it is
/// shown.
pub(crate) fn copies(p: &Picture<'_>, fields_before: u64) -> (u64, u64) {
    shown(
        p.sequence.progressive,
        p.repeat_first_field,
        p.top_field_first,
        fields_before,
    )
}

/// [`copies`] from the flags themselves: in a progressive sequence one, two or three frame
/// periods; otherwise two fields, or three with `repeat_first_field`.
fn shown(progressive: bool, repeat: bool, top_first: bool, fields_before: u64) -> (u64, u64) {
    if progressive {
        let n = 1 + u64::from(repeat) * (1 + u64::from(top_first));
        return (n, 2 * n);
    }
    let fields = 2 + u64::from(repeat);
    let end = fields_before + fields;
    (end.div_ceil(2) - fields_before.div_ceil(2), fields)
}

/// An error writing the output.
pub(crate) fn write_failed(e: &io::Error) -> Failure {
    Failure::new(1, format!("can't write the output: {}", e.kind()))
}

#[cfg(test)]
mod tests;
