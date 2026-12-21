//! A transport stream's packets within a stretch. A transport stream has no index, so the
//! reading starts at a byte position found by bisection: the latest one whose stream's first
//! PES packet after it is shown at or before the stretch's start, each look a bounded scan.
//! Where no keyframe comes between there and the start, the search starts again further back,
//! twice as far each time, down to the file's start. Each try stops at the first packet decoded
//! after the start, so a stream with few keyframes isn't read to its end at every try.
//!
//! Each packet listed is a PES packet. A muxer may put several audio frames in one, which
//! ffprobe's parser lists one by one: an audio stream's list holds fewer, longer packets here.

use std::ops::ControlFlow;

use pieria_core::{Error, Limits, Source};
use pieria_ts::TransportStream;

use super::reading::{Raw, Reading};
use super::{Interval, is_key};
use crate::Stream;
use crate::keyframes::{clock_ns, start_ticks};

/// How far past a position a look scans for the stream's next PES packet with a time.
const LOOK: u64 = 1 << 20;

/// How far back the first search further back goes, in nanoseconds: a second.
const FIRST_STEP: i64 = 1_000_000_000;

/// Reads stream `s`'s packets within each of `intervals`.
pub(super) fn read<S: Source + ?Sized>(
    source: &S,
    s: &Stream,
    intervals: &[Interval],
    limits: &Limits,
) -> Result<Vec<Reading>, Error> {
    let ts = pieria_ts::read(source, limits)?;
    let pid = u16::try_from(s.id).map_err(|_| Error::Invalid {
        at: 0,
        what: "a stream the file doesn't have",
    })?;
    let file = File {
        ts: &ts,
        pid,
        start: start_ticks(&ts),
    };
    intervals
        .iter()
        .map(|interval| stretch(source, &file, s, interval, limits))
        .collect()
}

/// Reads one stretch, from a point found for its start.
fn stretch<S: Source + ?Sized>(
    source: &S,
    file: &File<'_>,
    s: &Stream,
    interval: &Interval,
    limits: &Limits,
) -> Result<Reading, Error> {
    let Some(target) = interval.start_ns else {
        return from(source, file, s, interval, 0, limits);
    };
    let mut back = 0i64;
    loop {
        let at = seek(source, file, target.saturating_sub(back))?;
        let reading = from(source, file, s, interval, at, limits)?;
        if !reading.too_late {
            return Ok(reading);
        }
        back = if back == 0 {
            FIRST_STEP
        } else {
            back.saturating_mul(2)
        };
    }
}

/// The file being read and the stream's packet ID.
struct File<'a> {
    ts: &'a TransportStream,
    pid: u16,
    /// The file's earliest presentation time, in clock ticks.
    start: u64,
}

/// Reads the stretch from byte `at`, the stream's first packet at or after it.
fn from<S: Source + ?Sized>(
    source: &S,
    file: &File<'_>,
    s: &Stream,
    interval: &Interval,
    at: u64,
    limits: &Limits,
) -> Result<Reading, Error> {
    let (ts, pid, start) = (file.ts, file.pid, file.start);
    let mut reading = Reading::new(*interval, 0, at == 0, *limits).shown_after_decoded();
    pieria_ts::each_payload_between(source, ts, pid, at..u64::MAX, limits, |p, marked| {
        let Some(pts) = p.pts else {
            return Ok(ControlFlow::Continue(()));
        };
        // A keyframe where the muxer marked a random access point or the codec's headers start
        // one, as `pieria keyframes` tells them.
        reading.push(Raw {
            pts: Some(clock_ns(start, pts)),
            dts: Some(clock_ns(start, p.dts.unwrap_or(pts))),
            key: marked || is_key(&s.codec, &s.details, &p.data),
        })
    })?;
    reading.finish()?;
    Ok(reading)
}

/// The latest packet boundary whose stream's first PES packet after it is shown at or before
/// `target`, or the file's start.
fn seek<S: Source + ?Sized>(source: &S, file: &File<'_>, target: i64) -> Result<u64, Error> {
    let (ts, pid, start) = (file.ts, file.pid, file.start);
    let size = ts.packet_size.max(1);
    let (mut low, mut high) = (0u64, source.size().unwrap_or(0) / size);
    while high.saturating_sub(low) > 1 {
        let mid = low + (high - low) / 2;
        let at = mid.saturating_mul(size);
        let shown = pieria_ts::first_pts_between(source, ts, pid, at..at.saturating_add(LOOK))?
            .map(|t| clock_ns(start, t));
        match shown {
            Some(t) if t <= target => low = mid,
            _ => high = mid,
        }
    }
    Ok(low.saturating_mul(size))
}
