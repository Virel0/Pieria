//! Offline audio inspection. Findings are leads for listening, not a verdict on a release.
//! No reference file, external command, companion or persistent samples.

use std::ffi::OsString;

use pieria_check::scan::{self, SIX_HOURS_MS, Scan, Window, empty_window};
use pieria_core::Limits;

use crate::{Failure, USAGE, input::regular_file, print_json};

/// The interval, the file and the stream that `args` name.
pub(crate) fn parse(mut args: &[OsString]) -> Option<(Window, &OsString, Option<usize>)> {
    let (mut start, mut duration) = (None, None);
    while let [flag, value, more @ ..] = args {
        if flag == "--start-ms" && start.is_none() {
            start = Some(value.to_str()?.parse::<u64>().ok()?);
        } else if flag == "--duration-ms" && duration.is_none() {
            duration = Some(value.to_str()?.parse::<u64>().ok()?);
        } else {
            break;
        }
        args = more;
    }
    let (path, stream) = match args {
        [path] => (path, None),
        [path, index] => (path, Some(index.to_str()?.parse().ok()?)),
        _ => return None,
    };
    let start_ms = start.unwrap_or(0);
    let duration_ms = duration.unwrap_or(SIX_HOURS_MS);
    if path.to_string_lossy().starts_with("--")
        || start_ms > SIX_HOURS_MS * 4
        || !(1..=SIX_HOURS_MS).contains(&duration_ms)
    {
        return None;
    }
    Some((
        Window {
            start_ms,
            duration_ms,
        },
        path,
        stream,
    ))
}

/// Inspect one regular file and write a bounded report to standard output.
pub(crate) fn run(args: &[OsString]) -> Result<(), Failure> {
    let (window, path, stream) = parse(args).ok_or_else(|| Failure::new(2, USAGE.trim_end()))?;
    let file = regular_file(path).ok_or_else(|| Failure::new(3, "can't read a regular file"))?;
    let mut state = None;
    let decoded = pieria_audio::each_block_from(
        &file,
        stream,
        &Limits::default(),
        window.start_ms * 1_000_000,
        |_| {},
        |audio, speakers, at| scan::push(&mut state, window, audio, speakers, at),
    )
    .map_err(crate::failure)?;
    let report = state
        .ok_or_else(empty_window)
        .and_then(|s: Scan| s.finish(decoded.damaged))
        .map_err(crate::failure)?;
    print_json(&report)
}
