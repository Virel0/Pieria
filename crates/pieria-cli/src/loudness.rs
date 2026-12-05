//! `pieria loudness FILE [STREAM]` and `pieria loudness --album FILE...`: how loud an audio
//! stream is, by EBU R 128, and the ReplayGain 2.0 gain and peak it gives, as one line of JSON.

use std::ffi::OsString;

use pieria_core::Limits;
use pieria_loudness::{Loudness, Meter, ReplayGain};
use serde::Serialize;

use crate::{Failure, USAGE, failure, open, print_json};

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
const NOTHING: Loudness = Loudness {
    integrated: None,
    range: None,
    true_peak: None,
    sample_peak: None,
    samples: 0,
};

/// Runs the command on its arguments (those after `loudness`).
pub(crate) fn run(args: &[OsString]) -> Result<(), Failure> {
    let usage = || Failure::new(2, USAGE.trim_end());
    match args {
        [flag, files @ ..] if flag == "--album" => match files {
            [] => Err(usage()),
            _ => album(files),
        },
        [path] => track(path, None),
        [path, stream] => {
            let stream = stream
                .to_str()
                .and_then(|s| s.parse().ok())
                .ok_or_else(usage)?;
            track(path, Some(stream))
        }
        _ => Err(usage()),
    }
}

fn track(path: &OsString, stream: Option<usize>) -> Result<(), Failure> {
    let meter = measure(path, stream)?;
    let loudness = meter.as_ref().map_or(NOTHING, Meter::loudness);
    print_json(&Measured::from(&loudness))
}

/// Each file's first audio stream, and all of them as one album.
fn album(paths: &[OsString]) -> Result<(), Failure> {
    let mut meters = Vec::with_capacity(paths.len());
    for path in paths {
        meters.push(measure(path, None)?);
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

fn measure(path: &OsString, stream: Option<usize>) -> Result<Option<Meter>, Failure> {
    let file = open(path)?;
    pieria_loudness::measure_file(&file, stream, &Limits::default()).map_err(failure)
}
