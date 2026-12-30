//! `pieria ssim [--threads N] [--window gaussian|8x8] --width W --height H --format FORMAT
//! REFERENCE COPY`: each raw frame of COPY scored against REFERENCE's with SSIM, per plane and
//! weighed together, then the mean of each, as one line of JSON (`docs/decisions/ssim.md`).
//! FORMAT is `yuv420p`, `yuv420p10le`, `nv12` or `p010`. For Pieria's tests and benchmarks,
//! such as scoring a GPU encoder's output, decoded to raw by another tool, against its source.

use std::ffi::OsString;

use pieria_core::{Limits, Threads};
use pieria_quality::{Format, Layout, Scores, Window, compare};
use serde::Serialize;

use crate::{Failure, USAGE, failure, open, print_json};

/// One frame's scores, or the mean.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
struct Planes {
    y: f64,
    u: f64,
    v: f64,
    all: f64,
}

impl From<Scores> for Planes {
    fn from(s: Scores) -> Self {
        Self {
            y: s.y,
            u: s.u,
            v: s.v,
            all: s.all,
        }
    }
}

/// What is printed.
#[derive(Debug, Clone, PartialEq, Serialize)]
struct Report {
    window: &'static str,
    frames: Vec<Planes>,
    mean: Planes,
}

/// What the arguments ask for.
#[derive(Default)]
pub(crate) struct Options<'a> {
    threads: Option<Threads>,
    window: Window,
    width: Option<u32>,
    height: Option<u32>,
    format: Option<Format>,
    pub(crate) files: Vec<&'a OsString>,
}

/// Runs the command on its arguments (those after `ssim`).
pub(crate) fn run(args: &[OsString]) -> Result<(), Failure> {
    let usage = || Failure::new(2, USAGE.trim_end());
    let options = options(args).ok_or_else(usage)?;
    let (Some(width), Some(height), Some(format), [reference, copy]) = (
        options.width,
        options.height,
        options.format,
        options.files.as_slice(),
    ) else {
        return Err(usage());
    };
    let limits = Limits::default();
    let layout = Layout::new(format, width, height, &limits).map_err(failure)?;
    let (reference, copy) = (open(reference)?, open(copy)?);
    let threads = options.threads.unwrap_or_else(crate::locked::free_threads);
    let window = options.window;
    let summary = compare(&reference, &copy, &layout, window, &limits, threads).map_err(failure)?;
    print_json(&Report {
        window: match window {
            Window::Gaussian => "gaussian",
            Window::Blocks => "8x8",
        },
        frames: summary.frames.into_iter().map(Planes::from).collect(),
        mean: summary.mean.into(),
    })
}

/// The options and files in `args`, or `None` if they don't make sense.
pub(crate) fn options(args: &[OsString]) -> Option<Options<'_>> {
    let mut o = Options::default();
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let Some(flag) = arg.to_str().filter(|a| a.starts_with("--")) else {
            o.files.push(arg);
            continue;
        };
        let value = rest.next()?.to_str()?;
        let number = || value.parse::<u32>().ok().filter(|&n| n > 0);
        match flag {
            "--threads" => o.threads = Some(Threads::new(number()? as usize)),
            "--window" if value == "gaussian" => o.window = Window::Gaussian,
            "--window" if value == "8x8" => o.window = Window::Blocks,
            "--width" => o.width = Some(number()?),
            "--height" => o.height = Some(number()?),
            "--format" => o.format = Some(Format::from_name(value)?),
            _ => return None,
        }
    }
    Some(o)
}
