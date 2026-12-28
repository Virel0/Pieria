//! What each track's samples say about its timing, from the movie atom's sample tables and, in
//! a fragmented file, its movie fragments: where it ends, how long its samples last, and where
//! its first sample is.

use pieria_core::{Error, Limits, Source};
use pieria_mp4::{Movie, Sample, SampleSizes, Track};

use crate::keyframes::whole_fragments;

/// The most distinct sample durations kept per track; a frame rate needs only the commonest.
const MAX_DURATIONS: usize = 64;

/// How many of a track's first samples are looked at for its earliest presentation time: more
/// than any B-frame reordering spans.
const FIRST_SAMPLES: usize = 16;

/// One track's timing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Timing {
    /// Where its last sample ends, in the media's ticks.
    pub end: u64,
    /// Each sample duration seen, with how many samples had it.
    pub durations: Vec<(u32, u64)>,
    /// Where its first sample is, and its size.
    pub first: Option<(u64, u32)>,
    /// The earliest presentation time among its first samples, in the media's ticks.
    pub earliest: Option<i64>,
    /// How many of its first samples have been looked at for that.
    pub looked_at: usize,
    /// How many samples it has, in its sample tables and fragments.
    pub samples: u64,
    /// Their sizes' sum.
    pub bytes: u128,
    /// Their durations' sum, in the media's ticks.
    pub ticks: u128,
}

impl Timing {
    fn add(&mut self, duration: u32, count: u64) {
        self.samples = self.samples.saturating_add(count);
        self.ticks = self
            .ticks
            .saturating_add(u128::from(duration) * u128::from(count));
        if let Some((_, n)) = self.durations.iter_mut().find(|(d, _)| *d == duration) {
            *n = n.saturating_add(count);
        } else if self.durations.len() < MAX_DURATIONS {
            self.durations.push((duration, count));
        }
    }

    fn first(&mut self, sample: &Sample) {
        self.first.get_or_insert((sample.offset, sample.size));
        if self.looked_at < FIRST_SAMPLES {
            self.looked_at += 1;
            let t = sample.presentation_time;
            self.earliest = Some(self.earliest.map_or(t, |e| e.min(t)));
        }
    }

    /// The commonest sample duration.
    pub fn commonest(&self) -> Option<u32> {
        self.durations
            .iter()
            .filter(|(d, _)| *d > 0)
            .max_by_key(|(_, n)| *n)
            .map(|(d, _)| *d)
    }
}

/// Each of `movie`'s tracks' timing, in the movie's track order. A fragmented file's fragments
/// are walked once, to its end.
pub(super) fn timings<S: Source + ?Sized>(
    source: &S,
    movie: &Movie,
    limits: &Limits,
) -> Result<Vec<Timing>, Error> {
    let mut out: Vec<Timing> = movie.tracks.iter().map(tables).collect::<Result<_, _>>()?;
    for f in whole_fragments(source, movie, limits) {
        let f = f?;
        let Some(t) = movie
            .tracks
            .iter()
            .position(|t| t.id == f.track)
            .and_then(|i| out.get_mut(i))
        else {
            continue;
        };
        t.first(&f.sample);
        t.add(f.duration, 1);
        t.bytes = t.bytes.saturating_add(u128::from(f.sample.size));
        t.end = t
            .end
            .max(f.sample.decode_time.saturating_add(u64::from(f.duration)));
    }
    Ok(out)
}

/// A track's timing from its sample tables alone.
fn tables(t: &Track) -> Result<Timing, Error> {
    let mut timing = Timing {
        bytes: match &t.sample_tables.sizes {
            SampleSizes::Constant { size, count } => u128::from(*size) * u128::from(*count),
            SampleSizes::Each(sizes) => sizes.iter().map(|s| u128::from(*s)).sum(),
        },
        ..Timing::default()
    };
    for run in &t.sample_tables.times {
        timing.add(run.duration, u64::from(run.count));
        timing.end = timing
            .end
            .saturating_add(u64::from(run.count) * u64::from(run.duration));
    }
    for sample in pieria_mp4::samples(&t.sample_tables)?.take(FIRST_SAMPLES) {
        timing.first(&sample?);
    }
    Ok(timing)
}

/// How long a track lasts, in nanoseconds, as ffprobe gives a track's duration in the files
/// observed (`docs/observations/stream-durations.md`): its media header's duration, or what its
/// edit list shows of its media if that's shorter, the non-empty edits' durations in the
/// movie's time scale. In a fragmented file, whose headers may count only the samples in the
/// movie atom, or none, where its samples end in decode time if that's later.
pub(super) fn track_duration_ns(movie: &Movie, t: &Track, timing: &Timing) -> Option<u64> {
    let ns = |ticks: u64, scale: u32| {
        (ticks > 0 && scale > 0)
            .then(|| u64::try_from(u128::from(ticks) * 1_000_000_000 / u128::from(scale)).ok())
            .flatten()
    };
    let shown = t
        .edits
        .iter()
        .filter(|e| e.media_time.is_some())
        .map(|e| e.duration)
        .fold(0, u64::saturating_add);
    let header = match (
        ns(t.media_duration, t.timescale),
        ns(shown, movie.timescale),
    ) {
        (Some(media), Some(shown)) => Some(media.min(shown)),
        (media, shown) => media.or(shown),
    };
    if movie.fragmented {
        header.max(ns(timing.end, t.timescale))
    } else {
        header.or_else(|| ns(timing.end, t.timescale))
    }
}
