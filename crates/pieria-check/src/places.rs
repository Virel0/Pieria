//! The places of a file its sound is heard at, and how to reach each: a cluster of a Matroska
//! file, a stretch of a transport stream, or a time where the container has tables to find it by.

use std::io;

use pieria_core::{Error, Limits, Source};
use pieria_mkv::{FoundCluster, Matroska, cluster_after, past_filling};
use pieria_probe::{Container, Report};

use crate::clock::Clock;
use crate::report::Reason;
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

/// How many times the mean rate a stretch of a transport stream may have: films of a changing rate
/// reach three in busy scenes. Only a track that hasn't come to its passage's end is read so far.
const RICHER: u64 = 4;

/// How far past where it is expected a cluster is looked for.
const REACH: u64 = 8 * 1024 * 1024;

/// Up to what length a film's places may fall together for want of clusters: a longer one would
/// seem to have been heard throughout.
const CLIP_MS: u64 = 60_000;

/// The most clusters of a zone that are weighed against one another.
const WEIGHED: usize = 4096;

/// The most clusters of a clip gone through for the one a place is in.
const STEPS: usize = 4096;

/// What may come after the last cluster, by its ID: Cues, Tags, Chapters, Attachments and a second
/// SeekHead (RFC 9559, section 5.1).
const AFTER: [u32; 5] = [
    0x1C53_BB6B,
    0x1254_C367,
    0x1043_A770,
    0x1941_A469,
    0x114D_9B74,
];

/// One place, and how to read it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Way {
    /// From the Matroska cluster at this byte.
    Cluster(u64),
    /// The transport stream's bytes from here on, so many of them, and as many as the last for a
    /// track that has nothing at the end of those.
    Stretch(u64, u64, u64),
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
    /// How long it is.
    pub(crate) length_ms: u64,
    /// Whether the bytes left may not last for it.
    pub(crate) scant: bool,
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
    /// How long a passage is.
    length_ms: u64,
    shares: &'static [f64],
    container: Container,
    pub(crate) clock: Clock,
    size: Option<u64>,
    mkv: Option<&'a Matroska>,
    /// The clusters the cues know, as (time in ms on the file's timeline, byte).
    clusters: Vec<(u64, u64)>,
    lines: Option<&'a Lines>,
    /// Whether an MP4 file has tables of its samples, as all but fragmented ones do.
    tables: bool,
    /// Why the index couldn't be read, if it couldn't.
    pub(crate) lost: Option<Reason>,
    /// Why not all of the file is there, if that's known.
    pub(crate) lacks: Option<Reason>,
}

impl<'a> Places<'a> {
    /// The places of the file `report` describes, moved to where `lines` are.
    pub(crate) fn new(
        report: &Report,
        size: Option<u64>,
        mkv: Option<(&'a Matroska, &[pieria_mkv::CuePoint])>,
        tables: bool,
        lines: Option<&'a Lines>,
        lost: Option<Reason>,
    ) -> Self {
        let clock = Clock::of(report);
        let length = clock
            .length_ms()
            .map_or(LONGEST_MS, |d| (d / 8).min(LONGEST_MS));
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
            clock,
            size,
            mkv: mkv.map(|(m, _)| m),
            clusters,
            lines,
            tables,
            lost,
            lacks: None,
        }
    }

    /// Whether the file is a program stream, whose packets say when they play.
    pub(crate) fn packets(&self) -> bool {
        self.container == Container::MpegPs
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
        let place = |at_ms, way| Place {
            at_ms,
            way,
            settle_ms: 0,
            length_ms: self.length_ms,
            scant: false,
        };
        let from_start = place(0, Way::Start);
        // The start can always be heard.
        let unindexed = if index == 0 {
            Ok(from_start)
        } else {
            Err(Unreached::NoIndex)
        };
        let Some(duration) = self.clock.length_ms() else {
            // No length is known, so neither is any place but the start.
            return Ok(unindexed);
        };
        let (from, to) = self.zone(duration, share);
        let steps = (from..=to).step_by(1000).take(WEIGHED).map(|at| (at, ()));
        let at_ms = (duration as f64 * share) as u64;
        let at_ms = self
            .best(steps.chain([(at_ms, ())]), at_ms)
            .map_or(at_ms, |(at, ())| at);
        let time = place(at_ms, Way::Time(self.clock.at(at_ms)));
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

    /// A stretch of a transport stream of `size` bytes that lasts long enough, or as much as `bytes`
    /// are, for a passage that fits; and [`RICHER`] times that, as the rate varies and a track that
    /// has a hole goes on after it.
    fn stretch(&self, size: u64, duration: u64, share: f64, bytes: u64) -> Place {
        let wanted = self.length_ms + 2 * SETTLE_MS + 1000;
        let len = u128::from(size) * u128::from(wanted) / u128::from(duration.max(1));
        let len = u64::try_from(len).unwrap_or(u64::MAX).min(size);
        let held = len.min(bytes);
        // A whole number of packets of both sizes, 188 and 192 bytes, from the start.
        let from = ((size as f64 * share) as u64).min(size - held) / 9024 * 9024;
        let length_ms = if held < len {
            let lasts = u128::from(held) * u128::from(wanted) / u128::from(len.max(1));
            let lasts = u64::try_from(lasts).unwrap_or(wanted) / 4 * 3;
            let least = self.length_ms.min(SHORTEST_MS);
            lasts
                .saturating_sub(2 * SETTLE_MS)
                .clamp(least, self.length_ms)
        } else {
            self.length_ms
        };
        let richest = len.saturating_mul(RICHER).min(size - from);
        Place {
            at_ms: (duration as f64 * share) as u64,
            way: Way::Stretch(from, held, richest.min(bytes)),
            settle_ms: SETTLE_MS,
            length_ms,
            scant: bytes < richest,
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
        let cued = self.cued(share);
        let (from, within) = match cued {
            Some(at) => (at, 1),
            None => ((end as f64 * self.fitting(share)) as u64, REACH),
        };
        let whole = end <= size;
        let clip = whole && self.clock.length_ms().is_some_and(|d| d <= CLIP_MS);
        let known = |c: &FoundCluster| taken.contains(&Way::Cluster(c.at));
        let mut found = cluster_after(source, mkv, from, within, limits)?;
        if clip && cued.is_none() && found.as_ref().is_none_or(known) {
            // A clip may have its last cluster, or its only one, before the place: if nothing is
            // missing up to there, the place is in it.
            found = holding(source, mkv, from, limits)?;
        }
        let Some(found) = found else {
            return Ok(Err(Unreached::Missing));
        };
        if known(&found) {
            // One that doesn't say where it ends may not be what the place is in.
            return Ok(Err(if clip && found.end.is_some() {
                Unreached::Repeated
            } else if whole {
                Unreached::NoIndex
            } else {
                Unreached::Missing
            }));
        }
        let time = u128::from(found.time) * u128::from(mkv.info.timestamp_scale) / 1_000_000;
        let time = u64::try_from(time).unwrap_or(u64::MAX);
        let first = share == 0.0;
        Ok(Ok(Place {
            at_ms: self.clock.since(time),
            way: Way::Cluster(found.at),
            settle_ms: if first { 0 } else { SETTLE_MS },
            length_ms: self.length_ms,
            scant: false,
        }))
    }

    /// `share`, or an earlier one that leaves room for a passage.
    fn fitting(&self, share: f64) -> f64 {
        let room = (self.length_ms + SETTLE_MS) as f64;
        self.clock.length_ms().map_or(share, |d| {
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
        let (from, to) = self.zone(self.clock.length_ms()?, share);
        let places = self.clusters.iter();
        let places = places.map(|&(time, byte)| (self.clock.since(time), byte));
        let near = places.filter(|&(at, _)| at >= from && at <= to);
        let near = near.map(|(at, byte)| (at.saturating_add(SETTLE_MS), byte));
        self.best(near.take(WEIGHED), (to - from) / 2 + from)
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

/// The cluster byte `from` is in, or the last one where only what may follow it is there; `None` if
/// the clusters don't follow on one another up to there.
fn holding<S: Source + ?Sized>(
    source: &S,
    mkv: &Matroska,
    from: u64,
    limits: &Limits,
) -> Result<Option<FoundCluster>, Error> {
    let mut held: Option<FoundCluster> = None;
    let mut over = false;
    for _ in 0..STEPS {
        let (at, within) = match held {
            None => (0, 1),
            Some(FoundCluster { end: Some(end), .. }) => (past_filling(source, end)?, 1),
            // One that doesn't say where it ends goes on up to the next.
            Some(FoundCluster { at, .. }) => (at.saturating_add(1), REACH),
        };
        let next = cluster_after(source, mkv, at, within, limits)?;
        let Some(next) = next.filter(|next| held.is_none() || next.at <= from) else {
            if next.is_some() {
                return Ok(held);
            }
            over = true;
            break;
        };
        held = Some(next);
    }
    let Some(last) = held else {
        return Ok(None);
    };
    let Some(end) = last.end else {
        return Ok(held.filter(|_| over));
    };
    if from < end {
        return Ok(held);
    }
    let after = past_filling(source, end)?;
    if mkv
        .segment_end()
        .or(source.size())
        .is_some_and(|end| after >= end)
    {
        return Ok(held);
    }
    let mut id = [0; 4];
    match pieria_core::read_exact_at(source, after, &mut id) {
        Ok(()) | Err(Error::Truncated { .. }) => {}
        Err(e) => return Err(e),
    }
    Ok(held.filter(|_| AFTER.contains(&u32::from_be_bytes(id))))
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
