//! `pieria check` and `pieria check-source`: one bounded look at a file, here or on the host's
//! side of the pipes (`docs/decisions/check-source.md`).

use std::ffi::OsString;
use std::time::Duration;

use pieria_check::Options;
use pieria_core::Limits;

use crate::{Failure, USAGE, failure, open, print_json, ranges};

/// The options `args` start with, and what follows them.
fn options(mut args: &[OsString]) -> Option<(Options, &[OsString])> {
    let mut options = Options::default();
    let (mut bytes, mut time) = (None, None);
    while let [flag, value, rest @ ..] = args {
        let which = match flag.to_str() {
            Some("--max-bytes") => &mut bytes,
            Some("--max-ms") => &mut time,
            _ => break,
        };
        let value: u64 = value.to_str()?.parse().ok()?;
        if which.replace(value).is_some() {
            return None;
        }
        args = rest;
    }
    options.max_bytes = bytes.unwrap_or(options.max_bytes);
    options.max_time = time.map_or(options.max_time, Duration::from_millis);
    Some((options, args))
}

/// The options of `check`, and the file it's for.
pub(crate) fn file(args: &[OsString]) -> Option<(Options, &OsString)> {
    match options(args)? {
        (options, [path]) => Some((options, path)),
        _ => None,
    }
}

/// Checks a file by name.
pub(crate) fn run(args: &[OsString]) -> Result<(), Failure> {
    let (options, path) = file(args).ok_or_else(|| Failure::new(2, USAGE.trim_end()))?;
    let file = open(path)?;
    let report = pieria_check::check(&file, &options, &Limits::default()).map_err(failure)?;
    print_json(&report)
}

/// Checks the file the host serves.
pub(crate) fn host(args: &[OsString]) -> Result<(), Failure> {
    match options(args) {
        Some((options, [])) => ranges::run(ranges::Job::Check(options)),
        _ => Err(Failure::new(2, USAGE.trim_end())),
    }
}
