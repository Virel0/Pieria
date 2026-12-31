//! `pieria nmr [--threads N] [--delay SAMPLES] --channels C --rate HZ REFERENCE COPY`: COPY's
//! raw samples scored against REFERENCE's with a noise-to-mask ratio and a signal-to-noise
//! ratio, as one line of JSON (`docs/decisions/nmr.md`). Both are interleaved 32-bit float
//! little-endian samples; `--delay` skips that many samples per channel at the start of COPY,
//! such as an encoder's priming. For Pieria's tests and benchmarks, such as scoring an audio
//! encoder's output, decoded to raw by another tool, against its source.

use std::ffi::OsString;

use pieria_core::{Limits, Threads};
use pieria_quality::{Audio, BANDS, noise};
use serde::Serialize;

use crate::{Failure, USAGE, failure, open, print_json};

/// One band's mean ratio.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
struct Band {
    /// Its lower edge, in Hz.
    from: u32,
    nmr: f64,
}

/// What is printed.
#[derive(Debug, Clone, PartialEq, Serialize)]
struct Report {
    snr: f64,
    nmr: f64,
    bad: f64,
    frames: usize,
    bands: Vec<Band>,
}

/// What the arguments ask for.
#[derive(Default)]
pub(crate) struct Options<'a> {
    threads: Option<Threads>,
    delay: u64,
    channels: Option<u16>,
    rate: Option<u32>,
    pub(crate) files: Vec<&'a OsString>,
}

/// Runs the command on its arguments (those after `nmr`).
pub(crate) fn run(args: &[OsString]) -> Result<(), Failure> {
    let usage = || Failure::new(2, USAGE.trim_end());
    let options = options(args).map_err(|message| Failure::new(2, message))?;
    let (Some(channels), Some(rate), [reference, copy]) =
        (options.channels, options.rate, options.files.as_slice())
    else {
        return Err(usage());
    };
    let limits = Limits::default();
    let audio = Audio::new(channels, rate, options.delay, &limits).map_err(failure)?;
    let (reference, copy) = (open(reference)?, open(copy)?);
    let threads = options.threads.unwrap_or_else(crate::locked::free_threads);
    let scores = noise(&reference, &copy, &audio, &limits, threads).map_err(failure)?;
    print_json(&Report {
        snr: scores.snr,
        nmr: scores.nmr,
        bad: scores.bad,
        frames: scores.frames,
        // A band no bin falls in at this rate has no value, so it isn't listed.
        bands: BANDS
            .iter()
            .zip(scores.bands)
            .filter_map(|(&from, nmr)| Some(Band { from, nmr: nmr? }))
            .collect(),
    })
}

/// The options and files in `args`, or which option doesn't make sense and why.
pub(crate) fn options(args: &[OsString]) -> Result<Options<'_>, String> {
    let mut o = Options::default();
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let Some(flag) = arg.to_str().filter(|a| a.starts_with("--")) else {
            o.files.push(arg);
            continue;
        };
        let bad = |wanted: &str| format!("{flag} wants {wanted}");
        let value = rest.next().ok_or_else(|| bad("a value"))?;
        let value = value.to_str().ok_or_else(|| bad("a number"))?;
        let whole = |max: u32| {
            let n = value.parse::<u32>().ok().filter(|&n| n > 0 && n <= max);
            // The value itself isn't repeated: a misplaced argument may be a file's path.
            n.ok_or_else(|| match max {
                u32::MAX => bad("a whole number above 0"),
                _ => bad(&format!("a whole number from 1 to {max}")),
            })
        };
        match flag {
            "--threads" => o.threads = Some(Threads::new(whole(u32::MAX)? as usize)),
            "--delay" => {
                o.delay = value
                    .parse()
                    .map_err(|_| bad("a whole number of samples"))?
            }
            "--channels" => o.channels = u16::try_from(whole(u16::MAX.into())?).ok(),
            "--rate" => o.rate = Some(whole(u32::MAX)?),
            _ => return Err(format!("unknown option {flag}")),
        }
    }
    Ok(o)
}
