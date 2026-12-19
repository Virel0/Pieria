//! `pieria packets FILE [STREAM] [--intervals SPEC]`: one stream's packets, as
//! [`pieria_probe::packets`] lists them, printed as a [`pieria_probe::PacketList`] in one line
//! of JSON.
//!
//! `SPEC` is written as ffprobe's `-read_intervals` is: stretches apart by commas, each
//! `START%END` with times in seconds on the file's timeline (as `start_ns` gives it), where
//! `START` may be left out (the stream's start) and `END` may be a time, `+SECONDS` after the
//! stretch's first packet, `+#N` for N packets, or left out (the stream's end). Without
//! `--intervals`, the whole stream is listed.

use std::ffi::OsString;

use pieria_core::Limits;
use pieria_probe::{End, Interval};

use crate::{Failure, USAGE, failure, open, print_json};

/// Runs the command on its arguments after `packets`.
pub(crate) fn run(args: &[OsString]) -> Result<(), Failure> {
    let usage = || Failure::new(2, USAGE.trim_end());
    let text: Vec<&str> = args
        .iter()
        .map(|a| a.to_str().ok_or_else(usage))
        .collect::<Result<_, _>>()?;
    let file = args.first().ok_or_else(usage)?;
    let rest = text.get(1..).unwrap_or_default();
    let (stream, rest) = match rest {
        [n, rest @ ..] if !n.starts_with("--") => (Some(n.parse().map_err(|_| usage())?), rest),
        rest => (None, rest),
    };
    let intervals = match rest {
        [] => vec![Interval {
            start_ns: None,
            end: End::Open,
        }],
        ["--intervals", spec] => intervals(spec).ok_or_else(usage)?,
        _ => return Err(usage()),
    };
    let source = open(file)?;
    let list =
        pieria_probe::packets(&source, &Limits::default(), stream, &intervals).map_err(failure)?;
    print_json(&list)
}

/// The stretches `spec` writes, as ffprobe's `-read_intervals` does.
pub(crate) fn intervals(spec: &str) -> Option<Vec<Interval>> {
    spec.split(',').map(interval).collect()
}

fn interval(text: &str) -> Option<Interval> {
    let (start, end) = text.split_once('%').unwrap_or((text, ""));
    let start_ns = match start {
        "" => None,
        s => Some(seconds_ns(s)?),
    };
    if text.is_empty() {
        return None;
    }
    Some(Interval {
        start_ns,
        end: stretch_end(end)?,
    })
}

/// An interval's end: a time, `+SECONDS`, `+#N`, or nothing for the stream's end.
fn stretch_end(text: &str) -> Option<End> {
    if text.is_empty() {
        return Some(End::Open);
    }
    let Some(after) = text.strip_prefix('+') else {
        return Some(End::At(seconds_ns(text)?));
    };
    match after.strip_prefix('#') {
        Some(count) if !count.is_empty() && count.bytes().all(|b| b.is_ascii_digit()) => {
            Some(End::Packets(count.parse().ok()?))
        }
        Some(_) => None,
        None => Some(End::After(seconds_ns(after).filter(|d| *d >= 0)?)),
    }
}

/// Seconds written in decimal, with a sign and up to nine decimal places, in nanoseconds.
fn seconds_ns(text: &str) -> Option<i64> {
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    let all_digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if (whole.is_empty() && fraction.is_empty())
        || !all_digits(whole)
        || !all_digits(fraction)
        || fraction.len() > 9
    {
        return None;
    }
    let whole: i64 = if whole.is_empty() {
        0
    } else {
        whole.parse().ok()?
    };
    let mut nanos: i64 = if fraction.is_empty() {
        0
    } else {
        fraction.parse().ok()?
    };
    for _ in fraction.len()..9 {
        nanos = nanos.checked_mul(10)?;
    }
    let ns = whole.checked_mul(1_000_000_000)?.checked_add(nanos)?;
    Some(if negative { -ns } else { ns })
}

#[cfg(test)]
mod tests;
