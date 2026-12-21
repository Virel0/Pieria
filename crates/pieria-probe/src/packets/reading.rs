//! One stretch's reading: packets handed on in decode order from a point at or before the
//! stretch's start, kept from the keyframe at or before the start until the stretch's end.

use std::ops::ControlFlow;

use pieria_core::{Error, Limits};

use super::{End, Interval, Packet};

/// A packet as a container's reader hands it on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Raw {
    /// Its presentation time, in nanoseconds, if the container stores one.
    pub pts: Option<i64>,
    /// Its decode time, in nanoseconds, if the container stores one.
    pub dts: Option<i64>,
    /// Whether decoding can start from it.
    pub key: bool,
}

impl Raw {
    /// The time a stretch's start and end are compared with.
    fn time(&self) -> Option<i64> {
        self.pts.or(self.dts)
    }
}

/// A stretch being read.
#[derive(Debug)]
pub(crate) struct Reading {
    interval: Interval,
    limits: Limits,
    /// Whether the packets come from the stream's start, so that a first keyframe after the
    /// stretch's start may begin it, there being none before.
    from_start: bool,
    /// Whether the keyframe the stretch begins at has been found.
    landed: bool,
    /// The packets from the latest keyframe at or before the start, until it's known to be the
    /// last such.
    pending: Vec<Raw>,
    /// The stretch's packets.
    kept: Vec<Raw>,
    /// How many packets past the end to keep, to work out decode times.
    ahead: usize,
    /// Those packets.
    after: Vec<Raw>,
    /// Whether the end has been reached.
    ended: bool,
    /// Whether the first keyframe seen was already past the start, when packets didn't come
    /// from the stream's start: the reading must start earlier.
    pub too_late: bool,
    /// Whether no packet is shown before it's decoded, as in a transport stream, so that a
    /// packet decoded after the start says no keyframe from there on is shown at or before it.
    shown_after_decoded: bool,
}

impl Reading {
    /// A reading of `interval`, keeping `ahead` packets past its end, within `limits`.
    /// `from_start` says the packets come from the stream's start.
    pub(crate) fn new(interval: Interval, ahead: usize, from_start: bool, limits: Limits) -> Self {
        Self {
            interval,
            limits,
            from_start,
            landed: interval.start_ns.is_none(),
            pending: Vec::new(),
            kept: Vec::new(),
            ahead,
            after: Vec::new(),
            ended: false,
            too_late: false,
            shown_after_decoded: false,
        }
    }

    /// The same reading, of packets never shown before they're decoded: it stops looking for
    /// the keyframe at or before the start at the first packet decoded after the start.
    pub(crate) fn shown_after_decoded(mut self) -> Self {
        self.shown_after_decoded = true;
        self
    }

    /// How many packets the stretch holds so far.
    pub(crate) fn len(&self) -> usize {
        self.kept.len()
    }

    /// Takes the next packet in decode order; says to stop when nothing more is wanted.
    pub(crate) fn push(&mut self, raw: Raw) -> Result<ControlFlow<()>, Error> {
        if self.landed {
            return self.keep(raw);
        }
        let start = self.interval.start_ns.unwrap_or(i64::MIN);
        if !raw.key {
            // Decoded after the start: as a packet is shown no earlier than it's decoded, no
            // keyframe from here on is shown at or before the start.
            let past = self.shown_after_decoded && raw.dts.is_some_and(|d| d > start);
            if past && self.pending.is_empty() && !self.from_start {
                self.too_late = true;
                return Ok(ControlFlow::Break(()));
            }
            if past && !self.pending.is_empty() {
                return self.land(raw);
            }
            // Packets before the first keyframe can't be decoded, and aren't listed.
            if !self.pending.is_empty() {
                self.count(self.pending.len())?;
                self.pending.push(raw);
            }
            return Ok(ControlFlow::Continue(()));
        }
        if raw.time().is_some_and(|t| t <= start) {
            self.pending.clear();
            self.pending.push(raw);
            return Ok(ControlFlow::Continue(()));
        }
        if self.pending.is_empty() && !self.from_start {
            self.too_late = true;
            return Ok(ControlFlow::Break(()));
        }
        self.land(raw)
    }

    /// Begins the stretch at the pending keyframe, or at `raw` if none is pending, and takes
    /// `raw` in after the pending packets.
    fn land(&mut self, raw: Raw) -> Result<ControlFlow<()>, Error> {
        self.landed = true;
        for p in std::mem::take(&mut self.pending) {
            if self.keep(p)?.is_break() {
                return Ok(ControlFlow::Break(()));
            }
        }
        self.keep(raw)
    }

    /// Ends the reading at the stream's end: packets from a keyframe at or before the start
    /// with no keyframe after them are the stretch's.
    pub(crate) fn finish(&mut self) -> Result<(), Error> {
        if self.landed || self.too_late {
            return Ok(());
        }
        if self.pending.is_empty() && !self.from_start {
            // No keyframe at or before the start came after where the reading began.
            self.too_late = true;
            return Ok(());
        }
        self.landed = true;
        for p in std::mem::take(&mut self.pending) {
            if self.keep(p)?.is_break() {
                break;
            }
        }
        Ok(())
    }

    /// Keeps `raw` if the stretch takes it in, or as one of the packets past its end.
    fn keep(&mut self, raw: Raw) -> Result<ControlFlow<()>, Error> {
        if !self.ended {
            self.ended = self.ends_before(&raw);
            if !self.ended {
                self.count(self.kept.len())?;
                self.kept.push(raw);
                return Ok(ControlFlow::Continue(()));
            }
        }
        if self.after.len() < self.ahead {
            self.after.push(raw);
        }
        Ok(if self.after.len() < self.ahead {
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break(())
        })
    }

    /// Whether the stretch ends before `raw`.
    fn ends_before(&self, raw: &Raw) -> bool {
        let t = raw.time();
        match self.interval.end {
            End::Open => false,
            End::At(end) => t.is_some_and(|t| t >= end),
            End::After(length) => {
                let first = self.kept.first().and_then(Raw::time).or(t);
                first
                    .zip(t)
                    .is_some_and(|(f, t)| t >= f.saturating_add(length))
            }
            End::Packets(n) => u64::try_from(self.kept.len()).unwrap_or(u64::MAX) >= n,
        }
    }

    /// Checks that one more packet than `held` stays within the limits.
    fn count(&self, held: usize) -> Result<(), Error> {
        let n = u64::try_from(held).unwrap_or(u64::MAX).saturating_add(1);
        self.limits.elements(n, 0).map(|_| ())
    }

    /// The stretch's packets. With `decode` (a reorder count and a frame duration), each one's
    /// decode time is worked out from the presentation times, as for Matroska, which stores
    /// none: the packet `n` places after `reorder` packets is decoded when the `n`th earliest
    /// presentation time among the packets read is shown; the first `reorder` packets that
    /// many frames, less their place, before the earliest.
    pub(crate) fn into_packets(self, decode: Option<(u32, Option<i64>)>) -> Vec<Packet> {
        let shown: Option<Vec<i64>> = decode.map(|_| {
            let mut times: Vec<i64> = self
                .kept
                .iter()
                .chain(&self.after)
                .filter_map(|r| r.pts)
                .collect();
            times.sort_unstable();
            times
        });
        self.kept
            .iter()
            .enumerate()
            .map(|(n, r)| {
                let dts = match (decode, &shown) {
                    (Some((reorder, frame)), Some(times)) => worked_out(n, reorder, frame, times),
                    _ => r.dts,
                };
                Packet {
                    pts_ns: r.pts,
                    dts_ns: dts,
                    keyframe: r.key,
                }
            })
            .collect()
    }
}

/// The decode time of the packet at place `n` in decode order, from the sorted presentation
/// times `shown` of the packets read, `reorder` frames held back, frames `frame` nanoseconds
/// long.
fn worked_out(n: usize, reorder: u32, frame: Option<i64>, shown: &[i64]) -> Option<i64> {
    let reorder = usize::try_from(reorder).ok()?;
    match n.checked_sub(reorder) {
        Some(place) => shown.get(place).copied(),
        None => {
            let frames = i64::try_from(reorder - n).ok()?;
            shown.first()?.checked_sub(frame?.checked_mul(frames)?)
        }
    }
}
