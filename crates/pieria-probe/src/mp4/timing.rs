//! What each track's samples say about its timing, from the movie atom's sample tables and, in
//! a fragmented file, its movie fragments: where it ends, how long its samples last, and where
//! its first sample is.

use pieria_core::{Error, Limits, Source};
use pieria_mp4::{Movie, Sample, Track};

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
}

impl Timing {
    fn add(&mut self, duration: u32, count: u64) {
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
    for f in pieria_mp4::fragments(source, movie, limits) {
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
        t.end = t
            .end
            .max(f.sample.decode_time.saturating_add(u64::from(f.duration)));
    }
    Ok(out)
}

/// A track's timing from its sample tables alone.
fn tables(t: &Track) -> Result<Timing, Error> {
    let mut timing = Timing::default();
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
