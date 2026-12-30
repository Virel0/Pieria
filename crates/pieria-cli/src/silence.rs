//! `pieria silence [--threads N] [--noise LEVEL] [--duration SECONDS] FILE [STREAM]`: the
//! stretches of silence in an audio stream, as ffmpeg's `silencedetect` reports them, as one
//! line of JSON (`docs/decisions/silence.md`).

use std::ffi::OsString;
use std::ops::ControlFlow;

use pieria_audio::Audio;
use pieria_core::{Limits, Threads};
use pieria_silence::{Detector, noise_level};
use serde::Serialize;

use crate::input::open_audio;
use crate::{Failure, USAGE, failure, print_json};

/// `silencedetect`'s defaults: −60 dB for at least 2 seconds.
const NOISE: f64 = 0.001;
const DURATION: f64 = 2.0;

/// One silence, in seconds from the stream's start.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
struct Found {
    start: f64,
    end: f64,
    duration: f64,
}

/// What is printed.
#[derive(Debug, Clone, PartialEq, Serialize)]
struct Report {
    silences: Vec<Found>,
    /// Samples per channel read, and their rate.
    samples: u64,
    sample_rate: u32,
}

/// What the arguments ask for.
pub(crate) struct Options<'a> {
    threads: Option<Threads>,
    noise: f64,
    seconds: f64,
    pub(crate) path: &'a OsString,
    stream: Option<usize>,
}

/// Reads the arguments after `silence`, or `None` where they aren't understood.
pub(crate) fn options(args: &[OsString]) -> Option<Options<'_>> {
    let (mut threads, mut noise, mut seconds) = (None, NOISE, DURATION);
    let mut rest = args;
    while let [flag, value, more @ ..] = rest {
        let value = value.to_str();
        let number = || value.and_then(|v| v.parse::<f64>().ok());
        if flag == "--threads" {
            let n = number().filter(|&n| n >= 1.0)?;
            threads = Some(Threads::new(n as usize));
        } else if flag == "--noise" {
            noise = value.and_then(noise_level)?;
        } else if flag == "--duration" {
            seconds = number()?;
        } else {
            break;
        }
        rest = more;
    }
    let (path, stream) = match rest {
        [path] => (path, None),
        [path, stream] => (path, Some(stream.to_str()?.parse().ok()?)),
        _ => return None,
    };
    Some(Options {
        threads,
        noise,
        seconds,
        path,
        stream,
    })
}

/// Runs the command on its arguments (those after `silence`).
pub(crate) fn run(args: &[OsString]) -> Result<(), Failure> {
    let usage = || Failure::new(2, USAGE.trim_end());
    let Options {
        threads,
        noise,
        seconds,
        path,
        stream,
    } = options(args).ok_or_else(usage)?;
    let threads = threads.unwrap_or_else(crate::locked::free_threads);
    let file = open_audio(path)?;
    let mut detector: Option<(Detector, u32)> = None;
    let mut refused = None;
    let decoded = pieria_audio::each_block_threaded(
        &file,
        stream,
        &Limits::default(),
        threads,
        |audio, _| {
            let rate = match audio {
                Audio::Int(b) => b.sample_rate,
                Audio::Float(b) => b.sample_rate,
            };
            let (d, _) = match &mut detector {
                Some(d) => d,
                None => match Detector::new(noise, seconds, rate) {
                    Ok(d) => detector.insert((d, rate)),
                    Err(e) => {
                        refused = Some(e);
                        return Ok(ControlFlow::Break(()));
                    }
                },
            };
            match audio {
                Audio::Int(b) => d.integers(b),
                Audio::Float(b) => d.floats(b),
            }
            Ok(ControlFlow::Continue(()))
        },
    )
    .map_err(failure)?;
    if refused.is_some() {
        return Err(usage());
    }
    let (silences, rate) = match detector {
        Some((d, rate)) => (d.finish(), rate),
        None => (Vec::new(), 0),
    };
    let seconds = |n: u64| {
        if rate > 0 {
            n as f64 / f64::from(rate)
        } else {
            0.0
        }
    };
    print_json(&Report {
        silences: silences
            .iter()
            .map(|s| Found {
                start: seconds(s.start),
                end: seconds(s.end),
                duration: seconds(s.end - s.start),
            })
            .collect(),
        samples: decoded.samples,
        sample_rate: rate,
    })
}
