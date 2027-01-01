//! The places of a file its sound is heard at, and how to reach each: a cluster of a Matroska
//! file, a stretch of a transport stream, or a time where the container has tables to find it by.

use std::io;

use pieria_core::{Error, Limits, Source};
use pieria_mkv::Matroska;
use pieria_probe::{Container, Report};

use crate::subtitles::Lines;

/// Where in the film each place is, as a share of its length, in the order they're heard: should
/// the bytes or the time run out, the start, the middle and the end come first.
const SHARES: [f64; 5] = [0.05, 0.5, 0.9, 0.25, 0.75];

/// How far to either side of its share a place may be moved to where lines are spoken.
const ZONE: f64 = 0.05;

/// The longest passage, and the shortest worth hearing at a place of its own.
const LONGEST_MS: u64 = 6000;
const SHORTEST_MS: u64 = 1000;

/// What is left out after starting midway, before decoders have settled and every track has
/// come up.
const SETTLE_MS: u64 = 400;

/// How far past where it is expected a cluster is looked for.
const REACH: u64 = 8 * 1024 * 1024;

/// Up to what length a film's places may fall together for want of clusters: a longer one would
/// seem to have been heard throughout.
const CLIP_MS: u64 = 60_000;

/// The most clusters of a zone that are weighed against one another.
const WEIGHED: usize = 4096;

/// One place, and how to read it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Way {
    /// From the Matroska cluster at this byte.
    Cluster(u64),
    /// The transport stream's bytes from here on, so many of them.
    Stretch(u64, u64),
    /// From this time on, in ms on the file's timeline.
    Time(u64),
    /// From the file's start, whose first sound is the passage's.
    Start,
}

/// A place to hear.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Place {
    /// About where it is, in ms from the film's start.
    pub(crate) at_ms: u64,
    pub(crate) way: Way,
    /// How long after the first sound that comes the passage starts.
    pub(crate) settle_ms: u64,
}

/// Why a place can't be reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unreached {
    /// The container has no way there but reading all that lies before.
    NoIndex,
    /// Nothing is there, as in a file that ends too soon.
    Missing,
    /// It is where another place is, in a clip of few clusters.
    Repeated,
}

/// Where a file's places are.
pub(crate) struct Places<'a> {
    pub(crate) length_ms: u64,
    shares: &'static [f64],
    container: Container,
    duration_ms: Option<u64>,
    start_ms: u64,
    size: Option<u64>,
    mkv: Option<&'a Matroska>,
    /// The clusters the cues know, as (time in ms on the file's timeline, byte).
    clusters: Vec<(u64, u64)>,
    lines: Option<&'a Lines>,
    /// Whether an MP4 file has tables of its samples, as all but fragmented ones do.
    tables: bool,
}

impl<'a> Places<'a> {
    /// The places of the file `report` describes, moved to where `lines` are.
    pub(crate) fn new(
        report: &Report,
        size: Option<u64>,
        mkv: Option<(&'a Matroska, &[pieria_mkv::CuePoint])>,
        tables: bool,
        lines: Option<&'a Lines>,
    ) -> Self {
        let duration_ms = report.duration_ns.map(|d| d / 1_000_000);
        let start = report.start_ns.unwrap_or(0).max(0).unsigned_abs();
        let length = duration_ms.map_or(LONGEST_MS, |d| (d / 8).min(LONGEST_MS));
        let (shares, length_ms) = if length < SHORTEST_MS {
            // All of a clip.
            (&SHARES[..1], LONGEST_MS)
        } else {
            (&SHARES[..], length)
        };
        let mut clusters: Vec<(u64, u64)> = mkv.map_or_else(Vec::new, |(mkv, cues)| {
            let scale = u128::from(mkv.info.timestamp_scale);
            let ms = |t: u64| u64::try_from(u128::from(t) * scale / 1_000_000).unwrap_or(u64::MAX);
            cues.iter().map(|c| (ms(c.time), c.cluster_at)).collect()
        });
        // A cluster's time is its first cue's.
        clusters.sort_unstable_by_key(|&(time, at)| (at, time));
        clusters.dedup_by_key(|&mut (_, at)| at);
        Self {
            length_ms,
            shares,
            container: report.container,
            duration_ms,
            start_ms: start / 1_000_000,
            size,
            mkv: mkv.map(|(m, _)| m),
            clusters,
            lines,
            tables,
        }
    }

    pub(crate) fn count(&self) -> usize {
        self.shares.len()
    }

    /// The way to place `index`, other than those `taken` before, reading from `source` what finding it takes and at most
    /// `bytes` for a stretch of a transport stream.
    pub(crate) fn way<S: Source + ?Sized>(
        &self,
        source: &S,
        index: usize,
        taken: &[Way],
        bytes: u64,
        limits: &Limits,
    ) -> Result<Result<Place, Unreached>, Error> {
        let whole = self.shares.len() == 1;
        let share = self.shares.get(index).copied().unwrap_or(0.0);
        let share = if whole { 0.0 } else { share };
        if let Some(mkv) = self.mkv {
            return self.cluster(source, mkv, share, taken, limits);
        }
        let from_start = Place {
            at_ms: 0,
            way: Way::Start,
            settle_ms: 0,
        };
        // The start can always be heard.
        let unindexed = if index == 0 {
            Ok(from_start)
        } else {
            Err(Unreached::NoIndex)
        };
        let Some(duration) = self.duration_ms else {
            // No length is known, so neither is any place but the start.
            return Ok(unindexed);
        };
        let (from, to) = self.zone(duration, share);
        let steps = (from..=to).step_by(1000).take(WEIGHED).map(|at| (at, ()));
        let at_ms = (duration as f64 * share) as u64;
        let at_ms = self
            .best(steps.chain([(at_ms, ())]), at_ms)
            .map_or(at_ms, |(at, ())| at);
        let time = Place {
            at_ms,
            way: Way::Time(self.start_ms.saturating_add(at_ms)),
            settle_ms: 0,
        };
        Ok(match (self.container, self.size) {
            _ if whole => Ok(from_start),
            (Container::MpegTs, Some(size)) => Ok(self.stretch(size, duration, share, bytes)),
            (Container::Mp4 | Container::QuickTime, _) if !self.tables => unindexed,
            (
                Container::Mp4
                | Container::QuickTime
                | Container::MpegPs
                | Container::Avi
                | Container::Ape
                | Container::Musepack,
                _,
            ) => Ok(time),
            // The rest decode from their start, which is worth it only for a small file.
            (_, Some(size)) if (size as f64 * share) < bytes as f64 => Ok(time),
            _ => unindexed,
        })
    }

    /// A stretch of a transport stream of `size` bytes that lasts long enough, or as long as
    /// `bytes` do.
    fn stretch(&self, size: u64, duration: u64, share: f64, bytes: u64) -> Place {
        let wanted = self.length_ms + 2 * SETTLE_MS + 1000;
        let len = u128::from(size) * u128::from(wanted) / u128::from(duration.max(1));
        let len = u64::try_from(len).unwrap_or(u64::MAX).min(bytes).min(size);
        // A whole number of packets of both sizes, 188 and 192 bytes, from the start.
        let from = ((size as f64 * share) as u64).min(size - len) / 9024 * 9024;
        Place {
            at_ms: (duration as f64 * share) as u64,
            way: Way::Stretch(from, len),
            settle_ms: SETTLE_MS,
        }
    }

    /// The Matroska cluster at `share` of the film, or near it where the most lines are.
    fn cluster<S: Source + ?Sized>(
        &self,
        source: &S,
        mkv: &Matroska,
        share: f64,
        taken: &[Way],
        limits: &Limits,
    ) -> Result<Result<Place, Unreached>, Error> {
        let size = self.size.unwrap_or(0);
        let end = mkv.segment_end().unwrap_or(size);
        let (from, within) = match self.cued(share) {
            Some(at) => (at, 1),
            None => ((end as f64 * self.fitting(share)) as u64, REACH),
        };
        let whole = end <= size;
        let clip = whole && self.duration_ms.is_some_and(|d| d <= CLIP_MS);
        let Some((at, time)) = pieria_mkv::cluster_after(source, mkv, from, within, limits)? else {
            // Past the last cluster of a clip that is whole, or of a file that isn't.
            return Ok(Err(if clip {
                Unreached::Repeated
            } else {
                Unreached::Missing
            }));
        };
        if taken.contains(&Way::Cluster(at)) {
            return Ok(Err(if clip {
                Unreached::Repeated
            } else if whole {
                Unreached::NoIndex
            } else {
                Unreached::Missing
            }));
        }
        let time = u128::from(time) * u128::from(mkv.info.timestamp_scale) / 1_000_000;
        let time = u64::try_from(time).unwrap_or(u64::MAX);
        let first = share == 0.0;
        Ok(Ok(Place {
            at_ms: time.saturating_sub(self.start_ms),
            way: Way::Cluster(at),
            settle_ms: if first { 0 } else { SETTLE_MS },
        }))
    }

    /// `share`, or an earlier one that leaves room for a passage.
    fn fitting(&self, share: f64) -> f64 {
        let room = (self.length_ms + SETTLE_MS) as f64;
        self.duration_ms.map_or(share, |d| {
            share.min((1.0 - room / d.max(1) as f64).max(0.0))
        })
    }

    /// The byte of the cluster to start at, if the cues know one near enough.
    fn cued(&self, share: f64) -> Option<u64> {
        if self.clusters.len() < 2 {
            return None;
        }
        if share == 0.0 {
            return self.clusters.first().map(|&(_, at)| at);
        }
        let (from, to) = self.zone(self.duration_ms?, share);
        let (from, to) = (self.start_ms + from, self.start_ms.saturating_add(to));
        let near = self
            .clusters
            .iter()
            .filter(|&&(at, _)| at >= from && at <= to);
        let places = near.map(|&(at, byte)| (at.saturating_sub(self.start_ms) + SETTLE_MS, byte));
        self.best(places.take(WEIGHED), (to - from) / 2 + from - self.start_ms)
            .map(|(_, byte)| byte)
    }

    /// The times a place may start between, in ms from the film's start: around its share, and
    /// early enough for a passage to fit.
    fn zone(&self, duration: u64, share: f64) -> (u64, u64) {
        let duration = duration as f64;
        let wide = (duration * ZONE).max(self.length_ms as f64);
        let last = duration - (self.length_ms + SETTLE_MS) as f64;
        let to = (duration * share + wide).min(last).max(0.0);
        let from = (duration * share - wide).clamp(0.0, to);
        (from as u64, to as u64)
    }

    /// Of passages by the time they start, the one most lines start in, or else the nearest to
    /// `centre`.
    fn best<T>(&self, all: impl Iterator<Item = (u64, T)>, centre: u64) -> Option<(u64, T)> {
        let spoken = |at: u64| {
            self.lines
                .map_or(0, |l| l.within(at, at.saturating_add(self.length_ms)))
        };
        all.max_by_key(|&(at, _)| (spoken(at), std::cmp::Reverse(at.abs_diff(centre))))
    }
}

/// Part of a source, as a source of its own.
pub(crate) struct Stretch<'a, S: ?Sized> {
    inner: &'a S,
    from: u64,
    len: u64,
}

impl<'a, S: ?Sized> Stretch<'a, S> {
    pub(crate) fn new(inner: &'a S, from: u64, len: u64) -> Self {
        Self { inner, from, len }
    }
}

impl<S: Source + ?Sized> Source for Stretch<'_, S> {
    fn size(&self) -> Option<u64> {
        Some(self.len)
    }

    fn read_ahead(&self) -> usize {
        self.inner.read_ahead()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        let left = usize::try_from(self.len.saturating_sub(offset)).unwrap_or(usize::MAX);
        let n = left.min(buf.len());
        let buf = buf.get_mut(..n).unwrap_or_default();
        self.inner.read_at(self.from.saturating_add(offset), buf)
    }
}

/// A transport stream's start and end with the middle left out, for describing it: its programs
/// are named at its start, its length is the time between its first and last pictures, and a
/// stream that has nothing to say for a while (subtitles) isn't worth reading on for.
pub(crate) struct Ends<'a, S: ?Sized> {
    inner: &'a S,
    size: u64,
}

/// How much of each end is read, whole packets of both sizes.
const HEAD: u64 = 9024 * 400;
const TAIL: u64 = 9024 * 100;

impl<'a, S: Source + ?Sized> Ends<'a, S> {
    /// Of a source long enough for there to be a middle.
    pub(crate) fn of(inner: &'a S) -> Option<Self> {
        let size = inner.size().filter(|&s| s > 2 * (HEAD + TAIL))?;
        Some(Self { inner, size })
    }

    /// Where the end that is read starts: a whole number of packets from the start.
    fn tail(&self) -> u64 {
        (self.size - TAIL) / 9024 * 9024
    }
}

impl<S: Source + ?Sized> Source for Ends<'_, S> {
    fn size(&self) -> Option<u64> {
        Some(HEAD + self.size - self.tail())
    }

    fn read_ahead(&self) -> usize {
        self.inner.read_ahead()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        if offset >= HEAD {
            let at = self.tail().saturating_add(offset - HEAD);
            return self.inner.read_at(at, buf);
        }
        let left = usize::try_from(HEAD - offset).unwrap_or(usize::MAX);
        let n = left.min(buf.len());
        self.inner
            .read_at(offset, buf.get_mut(..n).unwrap_or_default())
    }
}

#[cfg(test)]
mod tests;
