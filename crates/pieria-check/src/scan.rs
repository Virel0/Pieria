//! Looking for damage in decoded audio, sample by sample: what `pieria audio-check` reports of a
//! whole stream and [`check`](crate::check) of the passages it hears. Findings are leads for
//! listening, not a verdict. `docs/decisions/audio-check.md` says what each one is.

mod channel;
mod repeats;

use std::collections::BTreeMap;
use std::ops::ControlFlow;

use pieria_audio::Audio;
use pieria_core::Error;

use channel::Channel;

// For each kind, so that a loud master's peaks can't crowd out a single mute.
const MAX_FINDINGS: u64 = 128;
/// The longest interval looked at.
pub const SIX_HOURS_MS: u64 = 6 * 3600 * 1000;

/// What a finding is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum Kind {
    /// Samples held at full scale.
    NearFullScale,
    /// A short digital mute between loud samples.
    Dropout,
    /// A lone step in an otherwise smooth wave.
    Jump,
    /// A short passage repeated over and over.
    RepeatedAudio,
    /// The next block starts later than the last ended.
    TimelineGap,
    /// The next block starts before the last ended.
    TimelineOverlap,
}

/// One finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Finding {
    /// What it is.
    pub kind: Kind,
    /// The channel it is in; `None` for the timeline's.
    pub channel: Option<usize>,
    /// Where it starts.
    pub start_ms: u64,
    /// Where it ends.
    pub end_ms: u64,
}

/// The findings, up to a number of each kind.
#[derive(Debug, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Evidence {
    /// In order of time.
    pub findings: Vec<Finding>,
    /// How many more there were of each kind.
    pub omitted: BTreeMap<Kind, u64>,
    #[cfg_attr(feature = "serde", serde(skip))]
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

/// What a scan found, as `pieria audio-check` prints it.
#[derive(Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Report {
    /// The report's version.
    pub schema: u8,
    /// The stream's sample rate.
    pub sample_rate: u32,
    /// Its channels.
    pub channels: usize,
    /// How much of each was looked at.
    pub samples_per_channel: u64,
    /// Frames decoded with part of their audio damaged. Can include pre-roll, and leaves out
    /// frames that were stepped over.
    pub decoded_frames_with_partial_damage: u64,
    /// Whether the scan stopped at the interval's end rather than the stream's.
    pub window_limit_reached: bool,
    /// What it found.
    pub evidence: Evidence,
}

/// The interval of a stream to look at, on the file's timeline.
#[derive(Debug, Clone, Copy)]
pub struct Window {
    /// Where it starts.
    pub start_ms: u64,
    /// How long it is; at most [`SIX_HOURS_MS`].
    pub duration_ms: u64,
}

/// A scan of one stream's blocks, in order.
pub struct Scan {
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

/// The error for an interval that held no samples.
pub fn empty_window() -> Error {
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
    /// A scan of `window` of a stream of `rate` samples a second whose channels feed `speakers`.
    pub fn new(window: Window, rate: u32, speakers: &[u32]) -> Result<Self, Error> {
        if !(8_000..=192_000).contains(&rate) || !(1..=8).contains(&speakers.len()) {
            return Err(unsupported());
        }
        // So far into a stream that a time in milliseconds can't be worked out from a sample is
        // no time at all.
        let sample = |ms: u64| Some(ms.checked_mul(u64::from(rate))?.div_ceil(1000));
        let from = sample(window.start_ms);
        let until = window
            .start_ms
            .checked_add(window.duration_ms)
            .and_then(sample)
            .filter(|until| until.checked_mul(1000).is_some());
        let (Some(from), Some(until)) = (from, until) else {
            return Err(invalid());
        };
        Ok(Self {
            rate,
            speakers: speakers.to_vec(),
            channels: speakers.iter().map(|_| Channel::default()).collect(),
            from,
            until,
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

    /// Looks at one block, `at` samples from the file's start, and says whether more is wanted.
    /// Every block must have the rate and channels the scan was made for.
    pub fn block(&mut self, audio: &Audio<'_>, at: i64) -> Result<ControlFlow<()>, Error> {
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

    /// The report, with `damaged` frames counted by the decoder.
    pub fn finish(mut self, damaged: u64) -> Result<Report, Error> {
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

/// Hands a block to the scan in `scan`, making one for `window` with the first; refused when a
/// stream changes its rate or channels midway.
pub fn push(
    scan: &mut Option<Scan>,
    window: Window,
    audio: &Audio<'_>,
    speakers: &[u32],
    at: i64,
) -> Result<ControlFlow<()>, Error> {
    let (rate, channels) = match audio {
        Audio::Int(b) => (b.sample_rate, b.channels),
        Audio::Float(b) => (b.sample_rate, b.channels),
    };
    let state = match scan {
        Some(state) => state,
        None => scan.insert(Scan::new(window, rate, speakers)?),
    };
    if state.rate != rate || state.speakers != speakers || speakers.len() != usize::from(channels) {
        return Err(unsupported());
    }
    state.block(audio, at)
}

#[cfg(test)]
mod tests;
