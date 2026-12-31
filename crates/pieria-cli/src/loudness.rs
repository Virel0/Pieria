//! `pieria loudness [--threads N] FILE [STREAM]` and `pieria loudness [--threads N] --album
//! FILE...`: how loud an audio stream is, by EBU R 128, and the ReplayGain 2.0 gain and peak it
//! gives, as one line of JSON.

use std::ffi::OsString;

use pieria_core::{Limits, Threads};
use pieria_loudness::{Loudness, Meter, ReplayGain};
use serde::Serialize;

use crate::input::open_audio;
use crate::{Failure, USAGE, failure, print_json};

/// One stream's or album's measurement, as printed. Values a stream doesn't have, such as the
/// loudness of silence, are `null`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Measured {
    /// Integrated loudness, LUFS.
    pub(crate) integrated_lufs: Option<f64>,
    /// Loudness range, LU.
    pub(crate) range_lu: Option<f64>,
    /// True peak, dBTP.
    pub(crate) true_peak_dbtp: Option<f64>,
    /// Sample peak, dBFS.
    pub(crate) sample_peak_dbfs: Option<f64>,
    /// ReplayGain 2.0's gain, dB.
    pub(crate) replaygain_gain_db: Option<f64>,
    /// ReplayGain 2.0's peak, a fraction of full scale: the true peak.
    pub(crate) replaygain_peak: Option<f64>,
    /// Samples per channel measured.
    pub(crate) samples: u64,
}

impl From<&Loudness> for Measured {
    fn from(l: &Loudness) -> Self {
        let gain = ReplayGain::of(l);
        Self {
            integrated_lufs: l.integrated,
            range_lu: l.range,
            true_peak_dbtp: l.true_peak,
            sample_peak_dbfs: l.sample_peak,
            replaygain_gain_db: gain.map(|g| g.gain_db),
            replaygain_peak: gain.map(|g| g.peak),
            samples: l.samples,
        }
    }
}

/// An album's tracks, each measured alone, and the album measured as one.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Album {
    pub(crate) tracks: Vec<Measured>,
    pub(crate) album: Measured,
}

/// What nothing measured gives: a stream without audio.
pub(crate) const NOTHING: Loudness = Loudness {
    integrated: None,
    range: None,
    true_peak: None,
    sample_peak: None,
    samples: 0,
};

/// The most threads loudness takes when `--threads` doesn't say: its measuring runs on the
/// calling thread and bounds the job, so past 4 threads (which ALAC on 4 cores still gains
/// from) more decoding threads only cost.
const MOST_BY_DEFAULT: usize = 4;

/// The threads loudness takes of the `free` ones when `--threads` doesn't say.
pub(crate) fn by_default(free: Threads) -> Threads {
    Threads::new(free.get().min(MOST_BY_DEFAULT))
}

/// The files the arguments after `loudness` name, so far as they're understood.
pub(crate) fn files(args: &[OsString]) -> &[OsString] {
    let args = match args {
        [flag, _, rest @ ..] if flag == "--threads" => rest,
        _ => args,
    };
    match args {
        [flag, files @ ..] if flag == "--album" => files,
        _ => args.get(..1).unwrap_or_default(),
    }
}

/// Runs the command on its arguments (those after `loudness`). With `--threads` above 1, the
/// default unless the machine has no processor free, the audio is decoded on a thread of its
/// own while the calling thread measures it; `--threads 1` does both on one thread, with the same
/// result. Without `--threads` it takes the free processors, at most [`MOST_BY_DEFAULT`].
pub(crate) fn run(args: &[OsString]) -> Result<(), Failure> {
    let usage = || Failure::new(2, USAGE.trim_end());
    let (threads, args) = match args {
        [flag, count, rest @ ..] if flag == "--threads" => {
            let count = count
                .to_str()
                .and_then(|s| s.parse().ok())
                .filter(|&n| n > 0)
                .ok_or_else(usage)?;
            (Some(Threads::new(count)), rest)
        }
        _ => (None, args),
    };
    let threads = || threads.unwrap_or_else(|| by_default(crate::locked::free_threads()));
    match args {
        [flag, files @ ..] if flag == "--album" => match files {
            [] => Err(usage()),
            _ => album(files, threads()),
        },
        [path] => track(path, None, threads()),
        [path, stream] => {
            let stream = stream
                .to_str()
                .and_then(|s| s.parse().ok())
                .ok_or_else(usage)?;
            track(path, Some(stream), threads())
        }
        _ => Err(usage()),
    }
}

fn track(path: &OsString, stream: Option<usize>, threads: Threads) -> Result<(), Failure> {
    let meter = measure(path, stream, threads)?;
    let loudness = meter.as_ref().map_or(NOTHING, Meter::loudness);
    print_json(&Measured::from(&loudness))
}

/// Each file's first audio stream, and all of them as one album.
fn album(paths: &[OsString], threads: Threads) -> Result<(), Failure> {
    let mut meters = Vec::with_capacity(paths.len());
    for path in paths {
        meters.push(measure(path, None, threads)?);
    }
    let tracks = meters
        .iter()
        .map(|m| Measured::from(&m.as_ref().map_or(NOTHING, Meter::loudness)))
        .collect();
    let album = Meter::album(meters.iter().flatten());
    print_json(&Album {
        tracks,
        album: Measured::from(&album),
    })
}

fn measure(
    path: &OsString,
    stream: Option<usize>,
    threads: Threads,
) -> Result<Option<Meter>, Failure> {
    let file = open_audio(path)?;
    pieria_loudness::measure_file_threaded(&file, stream, &Limits::default(), threads)
        .map_err(failure)
}
