//! A program stream's clock: where it starts again, as where program streams are joined end to
//! end, and one timeline across that and its 33-bit wrap.
//!
//! The clock references of its packs only go up, so one that goes back marks a restart. The
//! start of the file is read whole; the rest is looked at in steps, and a restart between two
//! looks is found by bisection, so a file isn't read through to be described. A piece shorter
//! than a step can go unseen.

use std::ops::ControlFlow;

use pieria_core::{Error, Source};

use super::units::{Mark, Unit, next_pack, walk};

/// How many ticks the clock counts before it starts from zero again.
const WRAP: u64 = 1 << 33;
/// A file whose first time is in the clock's last 60 seconds is counted from below zero.
const BELOW_ZERO: u64 = WRAP - 60 * 90_000;
/// How far back a clock reference goes for a restart: half a second, as damage or a careless
/// muxer may move one a little.
const BACK: u64 = 45_000;
/// How many restarts are looked for; the clock past the last is read as going on.
const RESTARTS: usize = 64;
/// How many looks are taken past the part read whole.
const LOOKS: u64 = 32;
/// How far a look reads for a pack.
const REACH: u64 = 1024 * 1024;
/// How near a seek comes to the pack it looks for.
const NEAR: u64 = 64 * 1024;
/// How much is read before and after a restart for the times there.
const AROUND: u64 = 512 * 1024;

/// A stretch of the file whose clock goes on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Piece {
    /// Where it starts in the file.
    start: u64,
    /// Its earliest first presentation time, as stored.
    first: u64,
    /// That time on the timeline.
    begins: i64,
}

impl Piece {
    fn time(&self, ticks: u64) -> i64 {
        self.begins.saturating_add(ahead(self.first, ticks))
    }
}

/// `ticks`, stored at `offset` of the file, on the timeline of `pieces`.
pub(super) fn time(pieces: &[Piece], offset: u64, ticks: u64) -> i64 {
    let after = pieces.partition_point(|p| p.start <= offset);
    pieces
        .get(after.saturating_sub(1))
        .map_or(0, |p| p.time(ticks))
}

/// How far `ticks` is past `from`, across the wrap: below zero when it is before.
fn ahead(from: u64, ticks: u64) -> i64 {
    let ahead = i64::try_from(ticks.wrapping_sub(from) % WRAP).unwrap_or(0);
    if ahead >= 1 << 32 {
        ahead - (1 << 33)
    } else {
        ahead
    }
}

/// Whether a clock reference of `to` after one of `from` is a restart.
fn went_back(from: u64, to: u64) -> bool {
    ahead(from, to) < -(BACK as i64)
}

/// Watches the packs' clock references for restarts.
#[derive(Default)]
pub(super) struct Clock {
    last: Option<Mark>,
    /// The packs on either side of each restart seen.
    restarts: Vec<(Mark, Mark)>,
}

impl Clock {
    /// Takes in the next pack looked at.
    pub fn push(&mut self, pack: Mark) {
        if let Some(last) = self.last
            && went_back(last.scr, pack.scr)
            && self.restarts.len() < RESTARTS
        {
            self.restarts.push((last, pack));
        }
        self.last = Some(pack);
    }

    /// The file's pieces, once its packs up to `read` have been taken in: looks at the rest, and
    /// reads the times around each restart. The timeline goes on after a restart from where the
    /// piece before it ended.
    pub fn pieces<S: Source + ?Sized>(
        mut self,
        source: &S,
        read: u64,
    ) -> Result<Vec<Piece>, Error> {
        let size = source.size().unwrap_or(0);
        let step = size.saturating_sub(read) / LOOKS;
        for i in 1..=LOOKS {
            if step == 0 {
                break;
            }
            // The last look is a little before the end, so it finds a pack.
            let at = read.saturating_add(i.saturating_mul(step))
                - if i == LOOKS { step.min(1 << 16) } else { 0 };
            if let Some(pack) = next_pack(source, at, at.saturating_add(REACH))? {
                self.push(pack);
            }
        }
        let first = first_time(source, 0)?.unwrap_or(0);
        let mut pieces = vec![Piece {
            start: 0,
            first,
            begins: i64::try_from(first).unwrap_or(0)
                - if first >= BELOW_ZERO { 1 << 33 } else { 0 },
        }];
        for (before, after) in self.restarts {
            let start = bisect(source, before, after)?;
            let (Some(last), Some(first)) = (pieces.last().copied(), first_time(source, start)?)
            else {
                continue;
            };
            let begins = end_time(source, &last, start)?.unwrap_or(last.begins);
            pieces.push(Piece {
                start,
                first,
                begins,
            });
        }
        Ok(pieces)
    }
}

/// Where to start reading for what comes at `ticks` of the timeline and after it: at a pack whose
/// clock reference is before that, near the last such, or 0 where none was found. A packet comes
/// before it's shown, so nothing earlier in the file is shown later, if its muxer kept the clock.
pub(super) fn before<S: Source + ?Sized>(
    source: &S,
    pieces: &[Piece],
    ticks: i64,
) -> Result<u64, Error> {
    let (mut low, mut top) = (0, source.size().unwrap_or(0));
    while top.saturating_sub(low) > NEAR {
        let mid = low + (top - low) / 2;
        match next_pack(source, mid, top)? {
            Some(pack) if time(pieces, pack.at, pack.scr) <= ticks => low = pack.at,
            _ => top = mid,
        }
    }
    Ok(low)
}

/// Where the clock starts again between two packs, the second's reference before the first's:
/// the first pack after the restart.
fn bisect<S: Source + ?Sized>(source: &S, mut low: Mark, high: Mark) -> Result<u64, Error> {
    let mut found = high.at;
    // No pack starts between `top` and `found`.
    let mut top = high.at;
    while top.saturating_sub(low.at) > 1 {
        let mid = low.at + (top - low.at) / 2;
        match next_pack(source, mid, top)? {
            Some(pack) if went_back(low.scr, pack.scr) => (found, top) = (pack.at, mid),
            Some(pack) => low = pack,
            None => top = mid,
        }
    }
    Ok(found)
}

/// The earliest of the streams' first presentation times from byte `from` on.
fn first_time<S: Source + ?Sized>(source: &S, from: u64) -> Result<Option<u64>, Error> {
    let mut seen: Vec<u16> = Vec::new();
    let mut first: Option<u64> = None;
    walk(source, from, from.saturating_add(AROUND), |unit, _| {
        if let Unit::Packet(p) = unit
            && let Some(pts) = p.pts
            && !seen.contains(&p.id)
        {
            seen.push(p.id);
            if first.is_none_or(|f| ahead(f, pts) < 0) {
                first = Some(pts);
            }
        }
        Ok(ControlFlow::Continue(()))
    })?;
    Ok(first)
}

/// Where on the timeline what's shown and heard of `piece` ends, before byte `to`: each
/// stream's latest time and the least time between two of its packets, a frame of video or a
/// packet of audio. Subpictures aren't counted.
fn end_time<S: Source + ?Sized>(source: &S, piece: &Piece, to: u64) -> Result<Option<i64>, Error> {
    // Each stream's number, latest time, last packet's time, and least step between two.
    let mut streams: Vec<(u16, i64, i64, Option<u64>)> = Vec::new();
    let from = to.saturating_sub(AROUND).max(piece.start);
    walk(source, from, to, |unit, _| {
        if let Unit::Packet(p) = unit
            && let Some(pts) = p.pts
            && !(0x20..=0x3F).contains(&p.id)
        {
            let t = piece.time(pts);
            match streams.iter_mut().find(|s| s.0 == p.id) {
                Some((_, latest, last, least)) => {
                    let step = t.abs_diff(*last);
                    if step > 0 {
                        *least = Some(least.map_or(step, |l| l.min(step)));
                    }
                    (*latest, *last) = (t.max(*latest), t);
                }
                None => streams.push((p.id, t, t, None)),
            }
        }
        Ok(ControlFlow::Continue(()))
    })?;
    let ends = streams.iter().map(|(_, latest, _, least)| {
        latest.saturating_add(i64::try_from(least.unwrap_or(0)).unwrap_or(0))
    });
    Ok(ends.max())
}
