//! Offline audio inspection. Findings are leads for listening, not a verdict on a release.
//! No reference file, external command, companion or persistent samples.

mod channel;
mod repeats;

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::ops::ControlFlow;

use pieria_audio::Audio;
use pieria_core::{Error, Limits};
use serde::Serialize;

use crate::{Failure, USAGE, input::regular_file, print_json};
use channel::Channel;

// For each kind, so that a loud master's peaks can't crowd out a single mute.
const MAX_FINDINGS: u64 = 128;
const SIX_HOURS_MS: u64 = 6 * 3600 * 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    NearFullScale,
    Dropout,
    Jump,
    RepeatedAudio,
    TimelineGap,
    TimelineOverlap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
struct Finding {
    kind: Kind,
    channel: Option<usize>,
    start_ms: u64,
    end_ms: u64,
}

#[derive(Default, Serialize)]
struct Evidence {
    findings: Vec<Finding>,
    omitted: BTreeMap<Kind, u64>,
    #[serde(skip)]
    kept: BTreeMap<Kind, u64>,
}

impl Evidence {
    fn flag(&mut self, rate: u32, channel: Option<usize>, kind: Kind, start: u64, end: u64) {
        let kept = self.kept.entry(kind).or_default();
        if *kept >= MAX_FINDINGS {
            *self.omitted.entry(kind).or_default() += 1;
            return;
        }
        *kept += 1;
        self.findings.push(Finding {
            kind,
            channel,
            start_ms: start * 1000 / u64::from(rate),
            end_ms: (end * 1000).div_ceil(u64::from(rate)),
        });
    }
}

#[derive(Serialize)]
struct Report {
    schema: u8,
    sample_rate: u32,
    channels: usize,
    samples_per_channel: u64,
    // Decoder counters can include pre-roll and do not count skipped frames.
    decoded_frames_with_partial_damage: u64,
    window_limit_reached: bool,
    evidence: Evidence,
}

#[derive(Clone, Copy)]
pub(crate) struct Window {
    start_ms: u64,
    duration_ms: u64,
}

impl Window {
    pub(crate) fn parse(mut args: &[OsString]) -> Option<(Self, &OsString, Option<usize>)> {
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
            Self {
                start_ms,
                duration_ms,
            },
            path,
            stream,
        ))
    }
}

struct Scan {
    rate: u32,
    speakers: Vec<u32>,
    channels: Vec<Channel>,
    from: u64,
    until: u64,
    next: Option<u64>,
    samples: u64,
    window_limit_reached: bool,
    evidence: Evidence,
}

fn unsupported() -> Error {
    Error::Unsupported {
        at: 0,
        what: "audio outside the inspection limits",
    }
}

fn empty_window() -> Error {
    Error::Invalid {
        at: 0,
        what: "no samples in this interval, check the stream start time and --start-ms",
    }
}

fn invalid() -> Error {
    Error::Invalid {
        at: 0,
        what: "invalid decoded audio",
    }
}

impl Scan {
    fn new(window: Window, rate: u32, speakers: &[u32]) -> Result<Self, Error> {
        if !(8_000..=192_000).contains(&rate) || !(1..=8).contains(&speakers.len()) {
            return Err(unsupported());
        }
        let sample = |ms: u64| (ms * u64::from(rate)).div_ceil(1000);
        Ok(Self {
            rate,
            speakers: speakers.to_vec(),
            channels: speakers.iter().map(|_| Channel::default()).collect(),
            from: sample(window.start_ms),
            until: sample(window.start_ms + window.duration_ms),
            next: None,
            samples: 0,
            window_limit_reached: false,
            evidence: Evidence::default(),
        })
    }

    // Preserve the packet clock for file-relative timestamps. Never compare waveforms
    // across a real gap. Container timestamp rounding can move the cut by a few samples.
    fn position(&mut self, at: u64) {
        if let Some(next) = self.next
            && next.abs_diff(at) > u64::from(self.rate) * 3 / 1000
        {
            let kind = if at > next {
                Kind::TimelineGap
            } else {
                Kind::TimelineOverlap
            };
            self.evidence
                .flag(self.rate, None, kind, at.min(next), at.max(next));
            for (index, channel) in self.channels.iter_mut().enumerate() {
                channel.finish(self.rate, index, &mut self.evidence);
                *channel = Channel::default();
            }
        }
    }

    fn block(&mut self, audio: &Audio<'_>, at: i64) -> Result<ControlFlow<()>, Error> {
        let end = at.checked_add(audio.len() as i64).ok_or_else(invalid)?;
        if end <= self.from as i64 || audio.is_empty() {
            return Ok(ControlFlow::Continue(()));
        }
        if at >= self.until as i64 {
            self.window_limit_reached = true;
            return Ok(ControlFlow::Break(()));
        }
        let start = at.max(self.from as i64) as u64;
        let stop = (end as u64).min(self.until);
        let skip = (start as i64 - at) as usize;
        let count = (stop - start) as usize;
        // Repeated packet timestamps cannot extend the sample budget indefinitely.
        self.samples = self
            .samples
            .checked_add(stop - start)
            .filter(|n| *n <= u64::from(self.rate) * (SIX_HOURS_MS / 1000))
            .ok_or_else(unsupported)?;
        self.position(start);
        for (i, channel) in self.channels.iter_mut().enumerate() {
            let mut pos = start;
            let mut inspect = |value: f32| {
                if !value.is_finite() {
                    return Err(invalid());
                }
                channel.push(value, pos, self.rate, i, &mut self.evidence);
                pos += 1;
                Ok(())
            };
            match audio {
                Audio::Int(b) => b
                    .channel_f32(i)
                    .ok_or_else(invalid)?
                    .skip(skip)
                    .take(count)
                    .try_for_each(&mut inspect)?,
                Audio::Float(b) => b
                    .channel(i)
                    .ok_or_else(invalid)?
                    .iter()
                    .copied()
                    .skip(skip)
                    .take(count)
                    .try_for_each(&mut inspect)?,
            }
            if pos != stop {
                return Err(invalid());
            }
        }
        self.next = Some(stop);
        Ok(if stop == self.until {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        })
    }

    fn finish(mut self, damaged: u64) -> Result<Report, Error> {
        let end = self.next.ok_or_else(empty_window)?;
        for (index, channel) in self.channels.iter_mut().enumerate() {
            channel.finish(self.rate, index, &mut self.evidence);
        }
        self.evidence
            .findings
            .sort_by_key(|f| (f.start_ms, f.channel));
        Ok(Report {
            schema: 1,
            sample_rate: self.rate,
            channels: self.channels.len(),
            samples_per_channel: self.samples,
            decoded_frames_with_partial_damage: damaged,
            window_limit_reached: self.window_limit_reached || end == self.until,
            evidence: self.evidence,
        })
    }
}

/// Inspect one regular file and write a bounded report to standard output.
pub(crate) fn run(args: &[OsString]) -> Result<(), Failure> {
    let (window, path, stream) =
        Window::parse(args).ok_or_else(|| Failure::new(2, USAGE.trim_end()))?;
    let file = regular_file(path).ok_or_else(|| Failure::new(3, "can't read a regular file"))?;
    let mut scan: Option<Scan> = None;
    let decoded = pieria_audio::each_block_from(
        &file,
        stream,
        &Limits::default(),
        window.start_ms * 1_000_000,
        |_| {},
        |audio, speakers, at| {
            let (rate, channels) = match audio {
                Audio::Int(b) => (b.sample_rate, b.channels),
                Audio::Float(b) => (b.sample_rate, b.channels),
            };
            let state = match &mut scan {
                Some(state) => state,
                None => scan.insert(Scan::new(window, rate, speakers)?),
            };
            if state.rate != rate
                || state.speakers != speakers
                || speakers.len() != usize::from(channels)
            {
                return Err(unsupported());
            }
            state.block(audio, at)
        },
    )
    .map_err(crate::failure)?;
    let report = scan
        .ok_or_else(empty_window)
        .and_then(|s| s.finish(decoded.damaged))
        .map_err(crate::failure)?;
    print_json(&report)
}

#[cfg(test)]
mod tests;
