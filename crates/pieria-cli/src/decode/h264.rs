//! `pieria decode` on H.264: an Annex B byte stream decoded on the processor by `pieria-h264`,
//! each frame's displayed part written as raw planes, Y, Cb then Cr, 4:2:0: a byte
//! a sample at 8 bits, and at 9 and 10 two bytes, little endian, holding the number it is.
//! Pictures decode on `--threads` worker threads, or one more than the processors offered, at
//! most 16, as ffmpeg's decoder takes (`pieria_h264::default_threads`); every count gives the
//! same bytes. The summary lists the frames' sizes and bit depths in runs, as a stream may change
//! either at an IDR picture.
//! Exit status 4 means the stream needs what the decoder doesn't do (`pieria_h264::Decoder`
//! names what it refuses).

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::path::Path;
use std::time::Instant;

use pieria_core::Limits;
use pieria_h264::{DecodeError, Frame, Stats, decode_threaded};
use serde::Serialize;

use super::write_failed;
use crate::gpu_decode::Units;
use crate::{Failure, failure, open};

/// A run of frames of one size and bit depth.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(crate) struct Sizes {
    pub(crate) width: u32,
    pub(crate) height: u32,
    /// Bits a sample: above 8, each is written in two bytes.
    pub(crate) bit_depth: u8,
    pub(crate) frames: u64,
}

/// The summary printed when the decode is done.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Summary {
    pub(crate) codec: &'static str,
    /// The first frame's size.
    pub(crate) width: u32,
    pub(crate) height: u32,
    /// The first frame's bits a sample.
    pub(crate) bit_depth: u8,
    /// Every frame's size and bit depth, in runs of frames alike in both, in output order: more
    /// than one where the stream changes either at an IDR picture.
    pub(crate) sizes: Vec<Sizes>,
    pub(crate) chroma: &'static str,
    pub(crate) frames: u64,
    pub(crate) pictures: u64,
    pub(crate) skipped_slices: u64,
    pub(crate) damaged_slices: u64,
    pub(crate) concealed_macroblocks: u64,
    pub(crate) dropped_pictures: u64,
    pub(crate) missing_references: u64,
    pub(crate) redundant_slices: u64,
    pub(crate) threads: usize,
    pub(crate) wall_seconds: f64,
}

/// Whether the input named `name` is H.264: by its extension, else by its first start code
/// leading to an H.264 NAL unit header rather than an MPEG-2 start code (0xB3, 0xB5, 0xB8, 0x00).
pub(crate) fn is_h264(name: &OsString) -> bool {
    let extension = Path::new(name)
        .extension()
        .and_then(OsStr::to_str)
        .map(str::to_ascii_lowercase);
    if matches!(extension.as_deref(), Some("h264" | "264" | "avc" | "jsv")) {
        return true;
    }
    let mut head = Vec::new();
    let read = File::open(name).and_then(|f| f.take(64).read_to_end(&mut head));
    if read.is_err() {
        return false;
    }
    let after = head
        .windows(3)
        .position(|w| w == [0, 0, 1])
        .map(|at| at + 3);
    // An access unit delimiter, a parameter set, an SEI message or a slice, forbidden bit clear.
    after
        .and_then(|at| head.get(at))
        .is_some_and(|&h| h & 0x80 == 0 && matches!(h & 0x1F, 1 | 5..=9))
}

/// The exit status and message for a decoding error.
fn decode_failure(e: DecodeError) -> Failure {
    match e {
        DecodeError::Stream(e) => failure(e),
        DecodeError::Write(kind) => Failure::new(1, format!("can't write the output: {kind}")),
    }
}

/// Writes a frame's planes, which the decoder hands on apart (`Decoder::set_planar`).
fn write_frame(out: &mut impl Write, f: &Frame<'_>) -> std::io::Result<()> {
    out.write_all(f.data)
}

/// Decodes the H.264 stream `input` into `output`.
pub(crate) fn decode(
    input: &OsString,
    output: &OsString,
    threads: Option<pieria_core::Threads>,
) -> Result<Summary, Failure> {
    let started = Instant::now();
    if Path::new(output)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("y4m"))
    {
        return Err(Failure::new(
            2,
            "YUV4MPEG2 output is MPEG-2 only: H.264 is written as raw planes",
        ));
    }
    let limits = Limits::default();
    let file = open(input)?;
    let out = File::create(output)
        .map_err(|e| Failure::new(1, format!("can't create the output: {}", e.kind())))?;
    let mut out = BufWriter::with_capacity(1 << 20, out);
    let threads = threads.unwrap_or_else(pieria_h264::default_threads);
    let mut units = Units::new(file, &limits);
    let mut sizes = Vec::<Sizes>::new();
    let decoded = decode_threaded(threads, limits, |d| -> Result<Stats, Failure> {
        d.set_planar(true);
        let mut sink = |f: &Frame<'_>| {
            match sizes.last_mut() {
                Some(run) if [run.width, run.height] == f.size && run.bit_depth == f.bit_depth => {
                    run.frames += 1;
                }
                _ => sizes.push(Sizes {
                    width: f.size[0],
                    height: f.size[1],
                    bit_depth: f.bit_depth,
                    frames: 1,
                }),
            }
            write_frame(&mut out, f)
        };
        while let Some(nal) = units
            .next_unit()
            .map_err(|e| Failure::new(3, format!("can't read the file: {}", e.kind())))?
        {
            d.push(&nal, &mut sink).map_err(decode_failure)?;
        }
        d.finish(&mut sink).map_err(decode_failure)?;
        Ok(d.stats())
    });
    let stats = decoded.map_err(failure)??;
    out.flush().map_err(|e| write_failed(&e))?;
    if stats.frames == 0 {
        return Err(Failure::new(5, "no H.264 picture in the input"));
    }
    let first = sizes.first().copied().unwrap_or(Sizes {
        width: 0,
        height: 0,
        bit_depth: 0,
        frames: 0,
    });
    Ok(Summary {
        codec: "h264",
        width: first.width,
        height: first.height,
        bit_depth: first.bit_depth,
        sizes,
        chroma: "4:2:0",
        frames: stats.frames,
        pictures: stats.pictures,
        skipped_slices: stats.skipped_slices,
        damaged_slices: stats.damaged_slices,
        concealed_macroblocks: stats.concealed_macroblocks,
        dropped_pictures: stats.dropped_pictures,
        missing_references: stats.missing_references,
        redundant_slices: stats.redundant_slices,
        threads: threads.get(),
        wall_seconds: started.elapsed().as_secs_f64(),
    })
}
