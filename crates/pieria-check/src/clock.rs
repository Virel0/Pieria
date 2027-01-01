//! The file's own timeline beside the film's: when the film starts on it, how long it lasts, and
//! the transport stream's clock, which goes back to 0 once a day.

use pieria_probe::{Container, Report};

/// How far a transport stream's clock counts, in its ticks, and how many make a millisecond.
const WRAP: u64 = 1 << 33;
const TICKS: u64 = 90;

/// A file's timeline.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Clock {
    /// Where the film starts on it.
    start_ms: i64,
    length_ms: Option<u64>,
    wraps: bool,
}

impl Clock {
    /// Of the file `report` describes.
    pub(crate) fn of(report: &Report) -> Self {
        use Container::{Matroska, Mp4, MpegTs, QuickTime, WebM};
        let start_ms = report.start_ns.unwrap_or(0) / 1_000_000;
        let length = report.duration_ns.map(|d| d / 1_000_000);
        // These say when the film ends, not how long it lasts.
        let ends = matches!(report.container, Matroska | WebM | Mp4 | QuickTime);
        let late = if ends { start_ms.max(0) } else { 0 };
        let length_ms = length.map(|l| {
            let left = l.saturating_sub(late.unsigned_abs());
            if left == 0 { l } else { left }
        });
        Self {
            start_ms,
            length_ms,
            wraps: report.container == MpegTs,
        }
    }

    /// Of a film that starts at 0.
    #[cfg(test)]
    pub(crate) fn lasting(length_ms: u64) -> Self {
        Self {
            length_ms: Some(length_ms),
            ..Self::default()
        }
    }

    /// How long the film is, if that's known.
    pub(crate) fn length_ms(&self) -> Option<u64> {
        self.length_ms
    }

    /// How far into the film the time `ms` is.
    pub(crate) fn since(&self, ms: u64) -> u64 {
        let wrap = i128::from(WRAP / TICKS);
        let mut since = i128::from(ms) - i128::from(self.start_ms);
        if self.wraps && since < -wrap / 2 {
            since += wrap;
        }
        u64::try_from(since.max(0)).unwrap_or(u64::MAX)
    }

    /// The time `since` ms into the film.
    pub(crate) fn at(&self, since: u64) -> u64 {
        since.saturating_add_signed(self.start_ms)
    }

    /// How much of the film is left from the time `ms` on.
    pub(crate) fn left(&self, ms: u64) -> Option<u64> {
        Some(self.length_ms?.saturating_sub(self.since(ms)))
    }

    /// `sample`, at `rate` a second, counted on if the clock went back to 0 between `near_ms` and
    /// it.
    pub(crate) fn onward(&self, sample: i64, rate: u32, near_ms: u64) -> i64 {
        let samples = |ticks: u128| ticks * u128::from(rate) / u128::from(TICKS * 1000);
        let wrap = i128::try_from(samples(u128::from(WRAP))).unwrap_or(0);
        let near = i128::from(near_ms) * i128::from(rate) / 1000;
        if self.wraps && near - i128::from(sample) > wrap / 2 {
            return i64::try_from(i128::from(sample) + wrap).unwrap_or(sample);
        }
        sample
    }
}

#[cfg(test)]
mod tests;
