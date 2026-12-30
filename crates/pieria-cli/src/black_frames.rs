//! `pieria black-frames FILE [STREAM] [--start SECONDS] [--length SECONDS] [--threshold LEVEL]
//! [--width W] [--api auto|vulkan|vaapi|nvdec|cpu] [--threads N]`: how much of each second's
//! picture is black, over a window of the video, as Melete reads it from ffmpeg's
//! `fps=1,scale=160:-2,format=gray,blackframe=amount=0:threshold=32` with `-ss` and `-t`
//! (`docs/decisions/black-frames.md`).
//!
//! The window starts `--start` seconds after the file's start (0 by default) and lasts
//! `--length` seconds (to the end by default). Its frames are decoded from the last keyframe
//! at or before its start; those shown before it or from its end on are left out. Second `n`
//! of the window is the last frame shown less than `n + ½` seconds into it (the one before
//! where none is), from the first frame's second to the window's last frame's end, rounded.
//! That frame is resized to `--width` (160 by default) by a height that keeps its shape, even,
//! and taken to full-range grey; the share of its samples below `--threshold` (32 by default),
//! in whole percent rounded down, is its `pblack`.
//!
//! It prints the seconds as one line of JSON: `frames`, each second's `t` and `pblack`, then
//! the `width` and `height` measured and the `decoder` (`vulkan`, `vaapi`, `nvdec`, or `cpu`
//! for MPEG-2 and for H.264, H.265 and AV1 decoded on the processor: with `--api cpu`, or with
//! `auto` where the machine has no GPU interface at all, and H.264 of 9 or 10 bits, or said to be
//! High 10 or High 4:2:2, with `auto` on every machine, as `gpu-decode` chooses).

use std::ffi::OsString;
use std::rc::Rc;
use std::sync::mpsc::{self, SyncSender};

use pieria_core::{Limits, Threads};
use serde::Serialize;

use pieria_gpu::decode::Codec as GpuCodec;

use crate::gpu_decode::cpu::deep;
use crate::gpu_decode::{Api, cpu, seconds_ns, vp9_choice};
use crate::stills::decoding::{Plan, Shown, Want, decode};
use crate::stills::grey::{grey, needs_chroma};
use crate::stills::picture::Planes;
use crate::stills::reading::{Codec, Opened, open_video};
use crate::{Failure, USAGE, print_json};

const SECOND: i64 = 1_000_000_000;

/// What the command was asked to do.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Options {
    pub(crate) input: OsString,
    stream: Option<usize>,
    start_ns: i64,
    length_ns: Option<i64>,
    threshold: u8,
    width: usize,
    pub(crate) api: Api,
    threads: Option<Threads>,
}

/// One second of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
struct Second {
    t: i64,
    pblack: u32,
}

/// What is printed.
#[derive(Debug, Clone, PartialEq, Serialize)]
struct Report {
    frames: Vec<Second>,
    width: usize,
    height: usize,
    decoder: &'static str,
}

/// Runs the command on its arguments (those after `black-frames`).
pub(crate) fn run(args: &[OsString]) -> Result<(), Failure> {
    let options = options(args).ok_or_else(|| Failure::new(2, USAGE.trim_end()))?;
    print_json(&measure(&options)?)
}

/// Reads the arguments, or `None` where they aren't understood.
pub(crate) fn options(args: &[OsString]) -> Option<Options> {
    let mut o = Options {
        input: OsString::new(),
        stream: None,
        start_ns: 0,
        length_ns: None,
        threshold: 32,
        width: 160,
        api: Api::Auto,
        threads: None,
    };
    let mut rest = args;
    let mut positional = Vec::new();
    while let [first, more @ ..] = rest {
        let Some(flag) = first.to_str().filter(|f| f.starts_with("--")) else {
            positional.push(first.clone());
            rest = more;
            continue;
        };
        let [value, more @ ..] = more else {
            return None;
        };
        let value = value.to_str()?;
        let count = || value.parse::<usize>().ok().filter(|&n| n > 0);
        match flag {
            "--start" => o.start_ns = seconds_ns(value)?,
            "--length" => o.length_ns = Some(seconds_ns(value)?),
            "--threshold" => o.threshold = value.parse().ok()?,
            "--width" => o.width = count().filter(|&n| n % 2 == 0 && n <= 8192)?,
            "--api" => o.api = Api::named(value)?,
            "--threads" => o.threads = Some(Threads::new(count()?)),
            _ => return None,
        }
        rest = more;
    }
    match positional.as_slice() {
        [input] => o.input = input.clone(),
        [input, stream] => {
            o.input = input.clone();
            o.stream = Some(stream.to_str()?.parse().ok()?);
        }
        _ => return None,
    }
    Some(o)
}

/// The tick of a time `rel` into the window: its second, rounded half up.
fn tick(rel: i64) -> i64 {
    rel.saturating_add(SECOND / 2).div_euclid(SECOND)
}

/// The frame chosen for the seconds from `tick` on: its planes (its luma alone where its grey
/// needs no more) and size.
struct Chosen {
    tick: i64,
    planes: Planes,
    /// The colour matrix its headers or the stream's name.
    matrix: Option<u8>,
}

/// How many chosen frames may wait for the measuring thread, each a copy of a picture.
const QUEUED: usize = 2;

/// What every second is measured with.
#[derive(Clone, Copy)]
struct Measuring {
    to: (usize, usize),
    threshold: u8,
    full_range: bool,
    threads: usize,
}

impl Measuring {
    /// The share of `c`'s grey samples below the threshold, in whole percent rounded down.
    fn pblack(&self, c: &Chosen) -> u32 {
        let grey = grey(&c.planes, self.to, c.matrix, self.full_range, self.threads);
        let black = grey.iter().filter(|&&s| s < self.threshold).count();
        (black * 100 / grey.len().max(1)) as u32
    }
}

/// Decodes the window and measures each second. The frames chosen are measured on a thread of
/// their own while the next are decoded.
fn measure(o: &Options) -> Result<Report, Failure> {
    let limits = Limits::default();
    let mut opened = open_video(&o.input, o.stream, &limits)?;
    opened.luma_only = !needs_chroma(opened.matrix, opened.full_range);
    let opened = opened;
    let height = crate::trickplay::picture_height(o.width, opened.size);
    let h264 = deep::settled(o.api, GpuCodec::H264, None, opened.deep);
    let measuring = Measuring {
        to: (o.width, height),
        threshold: o.threshold,
        full_range: opened.full_range,
        // MPEG-2's and MPEG-4 Part 2's decoding threads, and H.264's, H.265's, AV1's, VP8's and VP9's on the processor, keep
        // the processors busy, each taking its own count, so it is counted here only for a GPU's
        // (on Linux it can watch the processors for 50 ms).
        threads: match opened.codec {
            Codec::Mpeg2 | Codec::Mpeg4 | Codec::Vp8 | Codec::Vc1 => 1,
            Codec::H264 if on_processor(h264, GpuCodec::H264, &limits) => 1,
            Codec::H265 if on_processor(o.api, GpuCodec::H265, &limits) => 1,
            Codec::Av1 if on_processor(o.api, GpuCodec::Av1, &limits) => 1,
            Codec::Vp9 if o.api == Api::Cpu => 1,
            Codec::Vp9 if o.api == Api::Auto && vp9_choice::here(&limits).is_none() => 1,
            _ => o.threads.unwrap_or_else(crate::locked::free_threads).get(),
        },
    };
    let (send, chosen) = mpsc::sync_channel::<(Chosen, i64)>(QUEUED);
    let (frames, decoder) = std::thread::scope(|scope| {
        let measured = scope.spawn(move || {
            let mut frames = Vec::new();
            for (c, until_tick) in chosen {
                let pblack = measuring.pblack(&c);
                frames.extend((c.tick..until_tick).map(|t| Second { t, pblack }));
            }
            frames
        });
        let decoded = choose(o, &opened, &limits, &send);
        drop(send);
        let frames = measured
            .join()
            .map_err(|_| Failure::new(5, "measuring the frames failed"))?;
        decoded.map(|decoder| (frames, decoder))
    })?;
    Ok(Report {
        frames,
        width: o.width,
        height,
        decoder,
    })
}

/// Whether `codec` is decoded on the processor through `api` here.
fn on_processor(api: Api, codec: GpuCodec, limits: &Limits) -> bool {
    let present = |i| cpu::present(i, limits);
    cpu::chosen(api, codec, None, &present).unwrap_or(false)
}

/// Decodes the window and sends each second's frame, with the tick after the seconds it stands
/// for, to `send`. Gives the decoder used.
fn choose(
    o: &Options,
    opened: &Opened,
    limits: &Limits,
    send: &SyncSender<(Chosen, i64)>,
) -> Result<&'static str, Failure> {
    let from_ns = opened.start_ns.saturating_add(o.start_ns);
    let length = o.length_ns.unwrap_or(i64::MAX / 4);
    let until_ns = from_ns.saturating_add(length);
    let colour = |matrix| needs_chroma(matrix, opened.full_range);
    let emit = |c: Chosen, until_tick: i64| -> Result<(), Failure> {
        if c.tick >= until_tick {
            return Ok(());
        }
        send.send((c, until_tick))
            .map_err(|_| Failure::new(5, "measuring the frames stopped"))
    };
    // A frame is measured where it's in the window and no later frame of its second is
    // waiting: it may be the second's last.
    let want: Want = Rc::new(move |pts, waiting| {
        let rel = pts.saturating_sub(from_ns);
        let end = from_ns.saturating_add((tick(rel) * SECOND + SECOND / 2).min(length));
        (0..length).contains(&rel) && !waiting.any_between(pts, end)
    });
    let mut chosen: Option<Chosen> = None;
    let mut last_rel = None;
    let mut take = |shown: Shown<'_>| -> Result<(), Failure> {
        let rel = shown.pts_ns.saturating_sub(from_ns);
        if !(0..length).contains(&rel) {
            return Ok(());
        }
        let t = tick(rel);
        last_rel = Some(last_rel.map_or(rel, |l: i64| l.max(rel)));
        if let Some(c) = chosen.take_if(|c| c.tick < t) {
            emit(c, t)?;
        }
        if !want(shown.pts_ns, shown.waiting) {
            return Ok(());
        }
        let matrix = shown.view.matrix().or(opened.matrix);
        chosen = Some(Chosen {
            tick: chosen.as_ref().map_or(t, |c| c.tick.min(t)),
            planes: if colour(matrix) {
                shown.view.planes()
            } else {
                shown.view.luma_planes()
            }
            .turned(opened.turn),
            matrix,
        });
        Ok(())
    };
    let plan = Plan::Window { from_ns, until_ns };
    let decoder = decode(opened, plan, (o.api, o.threads), limits, &want, &mut take)?;
    if let (Some(c), Some(rel)) = (chosen, last_rel) {
        emit(c, tick(rel.saturating_add(opened.frame_ns)))?;
    }
    Ok(decoder)
}

#[cfg(test)]
mod tests;
