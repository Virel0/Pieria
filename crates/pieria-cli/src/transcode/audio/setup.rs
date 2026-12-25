//! What the audio is to become, and what its thread hands over: the stream as the containers describe it, and its frames.

use std::sync::Arc;

use pieria_fmp4::TrackSetup;
use pieria_remux::{Carried, rescale};

use super::super::hls::ticks;

/// What `--audio-codec` has the stream become.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Become {
    /// AAC LC.
    #[default]
    Aac,
    /// The stream as it is.
    Copy,
    Flac,
    Alac,
}

impl Become {
    pub(crate) fn named(name: &str) -> Option<Self> {
        match name {
            "aac" => Some(Self::Aac),
            "copy" => Some(Self::Copy),
            "flac" => Some(Self::Flac),
            "alac" => Some(Self::Alac),
            _ => None,
        }
    }

    /// Whether it's encoded without loss.
    pub(crate) fn lossless(self) -> bool {
        matches!(self, Self::Flac | Self::Alac)
    }
}

/// What the stream written is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AudioSetup {
    /// The AudioSpecificConfig of the AAC encoded here; zeros where `described` is given.
    pub(crate) config: [u8; 2],
    pub(crate) sample_rate: u32,
    pub(crate) channels: u8,
    /// Bits per second asked for; 0 where none were.
    pub(crate) bit_rate: u32,
    /// How the container describes a stream copied, or encoded losslessly; none for the AAC
    /// encoded here, which every container is told of by the fields above.
    pub(crate) described: Option<Arc<Described>>,
}

/// A stream as its container describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Described {
    pub(crate) carried: Carried,
    /// The ticks a second its frames' times count in: its samples, or for a copy a clock that
    /// holds the file's own times.
    pub(crate) clock: u32,
    /// Whether it's AAC, whose frames need the one before to be decoded.
    pub(crate) aac: bool,
}

/// One frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AudioFrame {
    /// When it's shown, in samples of the stream's rate (or ticks of [`Described::clock`]) on
    /// the file's timeline.
    pub(crate) samples: i64,
    /// The time that places it among the segments, likewise: `samples`, but for a copied frame
    /// the time the file stores, as `pieria remux` places it.
    pub(crate) placed: i64,
    /// How long it lasts, likewise.
    pub(crate) lasts: i64,
    /// The frame as the containers hold it: for AAC, the raw data block.
    pub(crate) data: Vec<u8>,
}

impl AudioSetup {
    /// `samples` of the stream's rate in nanoseconds, rounded down.
    pub(crate) fn ns(&self, samples: i64) -> i64 {
        let ns = i128::from(samples) * 1_000_000_000 / i128::from(self.sample_rate.max(1));
        i64::try_from(ns).unwrap_or(0)
    }

    /// Whether `frame` belongs after a segment that ends where a picture is shown, at `end_ns`.
    pub(crate) fn from(&self, frame: &AudioFrame, end_ns: i64) -> bool {
        self.after(frame.placed, end_ns)
    }

    /// The same of a frame placed at `placed`.
    pub(crate) fn after(&self, placed: i64, end_ns: i64) -> bool {
        match &self.described {
            None => self.ns(placed) >= end_ns,
            // Rounded as the picture's time was, so a frame stored at that time comes after it.
            Some(d) => rescale(placed, d.clock, 1_000_000_000) >= end_ns,
        }
    }

    /// When `frame` is shown on MPEG-TS's clock of `clock` ticks a second, moved on by
    /// `offset_ns`.
    pub(crate) fn in_ts(&self, frame: &AudioFrame, offset_ns: i64, clock: u32) -> i64 {
        match &self.described {
            None => ticks(self.ns(frame.samples).saturating_add(offset_ns), clock),
            Some(d) => {
                rescale(frame.samples, d.clock, clock).saturating_add(ticks(offset_ns, clock))
            }
        }
    }

    /// The MP4 track of a stream the container describes itself.
    pub(crate) fn mp4(&self) -> Option<&TrackSetup> {
        match self.described.as_deref().map(|d| &d.carried) {
            Some(Carried::Mp4(track)) => Some(track),
            _ => None,
        }
    }

    /// The ticks a second MP4 counts the stream in.
    pub(crate) fn timescale(&self) -> u32 {
        self.mp4().map_or(self.sample_rate, |t| t.timescale)
    }

    /// `frames` as MP4 holds them: when the first is shown in the track's ticks, and how long
    /// each lasts, so that each but a frame stored out of order starts at its own time.
    pub(crate) fn laid(&self, frames: &[AudioFrame]) -> Option<(i64, Vec<u32>)> {
        let clock = self
            .described
            .as_ref()
            .map_or(self.sample_rate, |d| d.clock);
        let at = |t: i64| rescale(t, clock, self.timescale());
        let first = at(frames.first()?.samples);
        let mut start = first;
        let durations = frames
            .iter()
            .map(|f| {
                let end = at(f.samples.saturating_add(f.lasts));
                let lasts = end.saturating_sub(start).clamp(0, i64::from(u32::MAX));
                start = start.saturating_add(lasts);
                u32::try_from(lasts).unwrap_or(u32::MAX)
            })
            .collect();
        Some((first, durations))
    }
}
