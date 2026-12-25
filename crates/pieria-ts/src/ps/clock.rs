//! A program stream's clock: where it starts again, as where program streams are joined end to
//! end, and one timeline across that and its 33-bit wrap.
//!
//! The clock references of its packs only go up, so one that goes back marks a restart, where the
//! presentation times go back too: otherwise the reference is damaged. The start of the file is
//! read whole; the rest is looked at in steps, and a restart between two looks is found by
//! bisection, so a file isn't read through to be described. A piece shorter than a step can go
//! unseen.

use std::ops::ControlFlow;

use pieria_core::{Error, Source};

use super::units::{Mark, Unit, steady_pack, walk};

/// How many ticks the clock counts before it starts from zero again.
const WRAP: u64 = 1 << 33;
/// A file whose first time is in the clock's last 60 seconds is counted from below zero.
const BELOW_ZERO: u64 = WRAP - 60 * 90_000;
/// How far back a clock reference goes for a restart: half a second, as damage or a careless
/// muxer may move one a little.
const BACK: u64 = 45_000;
/// How many restarts are looked for; the clock past the last is read as going on.
const RESTARTS: usize = 64;
/// How far the clock goes before times are counted from a new place, as they can be told apart
/// only within half its range of one.
const FAR: i64 = 1 << 31;
/// How many looks are taken past the part read whole.
const LOOKS: u64 = 32;
/// How far a look, or a step of a bisection, reads for a pack.
const REACH: u64 = 1024 * 1024;
/// How near a seek comes to the pack it looks for.
const NEAR: u64 = 64 * 1024;
/// How much is read before and after a restart for the times there.
const AROUND: u64 = 512 * 1024;

/// A stretch of the file whose times are counted from one place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Piece {
    /// Where it starts in the file.
    start: u64,
    /// The time they're counted from, as stored: where the clock starts, the earliest of the
    /// streams' first presentation times.
    first: u64,
    /// That time on the timeline.
    begins: i64,
    /// How many times the clock had started again.
    pub(super) restarts: usize,
}

impl Piece {
    fn time(&self, ticks: u64) -> i64 {
        self.begins.saturating_add(ahead(self.first, ticks))
    }
}

/// `ticks`, stored at `offset` of the file, on the timeline of `pieces`.
pub(super) fn time(pieces: &[Piece], offset: u64, ticks: u64) -> i64 {
    piece(pieces, offset).map_or(0, |p| p.time(ticks))
}

/// The piece byte `offset` of the file is in.
pub(super) fn piece(pieces: &[Piece], offset: u64) -> Option<&Piece> {
    let after = pieces.partition_point(|p| p.start <= offset);
    pieces.get(after.saturating_sub(1))
}

/// How far `ticks` is past `from`, across the wrap: below zero when it is before.
pub(super) fn ahead(from: u64, ticks: u64) -> i64 {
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

/// Whether a stream's time going from `from` to `to` bears out a restart between two packs: going
/// back at least half as far as their clock references do, or half a second. Damage to a
/// reference leaves the times going on.
fn bears_out((before, after): (Mark, Mark), from: u64, to: u64) -> bool {
    ahead(from, to) < (ahead(before.scr, after.scr) / 2).max(-(BACK as i64))
}

/// Whether `ticks` is nearer to `a` than to `b`.
fn nearer(ticks: u64, a: Mark, b: Mark) -> bool {
    ahead(a.scr, ticks).unsigned_abs() < ahead(b.scr, ticks).unsigned_abs()
}

/// Where times start to be counted from a new place.
enum Turn {
    /// The clock starts again, between two packs.
    Restart(Mark, Mark),
    /// It has only gone far, at a pack.
    Far(Mark),
}

/// Watches the packs' clock references for restarts.
#[derive(Default)]
pub(super) struct Clock {
    last: Option<Mark>,
    /// The packs on either side of what's a restart, or damage to one of the two.
    doubt: Option<(Mark, Mark)>,
    /// Each stream's last presentation time since the last restart, but for those that come and
    /// go.
    times: Vec<(u16, u64)>,
    /// The clock reference times were last counted from anew.
    from: Option<u64>,
    turns: Vec<Turn>,
    restarts: usize,
}

impl Clock {
    /// Takes in the next pack.
    pub fn pack(&mut self, pack: Mark) {
        let Some(last) = self.last.replace(pack) else {
            self.from = Some(pack.scr);
            return;
        };
        if let Some((before, after)) = self.doubt {
            // One that goes on from before the jump shows that it was damage.
            if nearer(pack.scr, before, after) {
                self.doubt = None;
            }
        } else if went_back(last.scr, pack.scr) && !self.times.is_empty() {
            // Before any time there's nothing to go on from.
            self.doubt = Some((last, pack));
        } else {
            self.goes_far(last, pack);
        }
    }

    /// Takes in a presentation time of the stream `id`, stored after the last pack.
    pub fn time(&mut self, id: u16, pts: u64) {
        if comes_and_goes(id) {
            return;
        }
        let known = self.times.iter_mut().find(|t| t.0 == id);
        if let Some(doubt) = self.doubt {
            // A stream not seen before can't tell.
            let Some(&mut (_, from)) = known else {
                return;
            };
            self.doubt = None;
            if bears_out(doubt, from, pts) {
                self.restart(doubt);
                self.times.clear();
                self.times.push((id, pts));
                return;
            }
            // Which of the two is the damaged one: the clock goes on from the other.
            if nearer(pts, doubt.0, doubt.1) {
                self.last = Some(doubt.0);
            }
        }
        match self.times.iter_mut().find(|t| t.0 == id) {
            Some(known) => known.1 = pts,
            None => self.times.push((id, pts)),
        }
    }

    fn restart(&mut self, (before, after): (Mark, Mark)) {
        if self.restarts < RESTARTS {
            self.restarts += 1;
            self.turns.push(Turn::Restart(before, after));
            self.from = Some(after.scr);
        }
    }

    /// Notes the pack if the clock has come far by it, but not since `last`, as damage would.
    fn goes_far(&mut self, last: Mark, pack: Mark) {
        if self.from.is_some_and(|from| ahead(from, pack.scr) > FAR)
            && ahead(last.scr, pack.scr) < FAR
            && self.turns.len() < 4 * RESTARTS
        {
            self.turns.push(Turn::Far(pack));
            self.from = Some(pack.scr);
        }
    }

    /// Takes in a pack some way after the last, where only the times near both can tell what a
    /// clock that went back between them is.
    fn look<S: Source + ?Sized>(&mut self, source: &S, pack: Mark) -> Result<(), Error> {
        let Some(last) = self.last.replace(pack) else {
            return Ok(());
        };
        if !went_back(last.scr, pack.scr) {
            self.goes_far(last, pack);
            return Ok(());
        }
        let (before, after) = (first_times(source, last.at)?, first_times(source, pack.at)?);
        let both = after.iter().find_map(|&(id, to)| {
            if comes_and_goes(id) {
                return None;
            }
            let &(_, from) = before.iter().find(|t| t.0 == id)?;
            Some((from, to))
        });
        match both {
            Some((from, to)) if !bears_out((last, pack), from, to) => {
                // The clock goes on from the one of the two that's nearer to its own times.
                if ahead(last.scr, from).unsigned_abs() < ahead(pack.scr, to).unsigned_abs() {
                    self.last = Some(last);
                }
            }
            _ => self.restart((last, pack)),
        }
        Ok(())
    }

    /// The file's pieces, once its packs up to `read` have been taken in: looks at the rest, and
    /// reads the times around each restart. The timeline goes on after a restart from where the
    /// piece before it ended.
    pub fn pieces<S: Source + ?Sized>(
        mut self,
        source: &S,
        read: u64,
    ) -> Result<Vec<Piece>, Error> {
        // Nothing after it said that it was damage.
        if let Some(doubt) = self.doubt.take() {
            self.restart(doubt);
        }
        let size = source.size().unwrap_or(0);
        let step = size.saturating_sub(read) / LOOKS;
        for i in 1..=LOOKS {
            if step == 0 {
                break;
            }
            // The last look is a little before the end, so it finds a pack.
            let at = read.saturating_add(i.saturating_mul(step))
                - if i == LOOKS { step.min(1 << 16) } else { 0 };
            if let Some(pack) = steady_pack(source, at, at.saturating_add(REACH))? {
                self.look(source, pack)?;
            }
        }
        let first = earliest(&first_times(source, 0)?).unwrap_or(0);
        let mut last = Piece {
            start: 0,
            first,
            begins: i64::try_from(first).unwrap_or(0)
                - if first >= BELOW_ZERO { 1 << 33 } else { 0 },
            restarts: 0,
        };
        let mut pieces = vec![last];
        for turn in self.turns {
            last = match turn {
                Turn::Far(pack) => Piece {
                    start: pack.at,
                    first: pack.scr,
                    begins: last.time(pack.scr),
                    restarts: last.restarts,
                },
                Turn::Restart(before, after) => {
                    let start = bisect(source, before, after)?;
                    let Some(first) = earliest(&first_times(source, start)?) else {
                        continue;
                    };
                    Piece {
                        start,
                        first,
                        begins: end_time(source, &last, start)?.unwrap_or(last.begins),
                        restarts: last.restarts + 1,
                    }
                }
            };
            pieces.push(last);
        }
        Ok(pieces)
    }
}

/// Whether a stream says little of the clock, as its packets come now and then: subpictures, and
/// those with numbers DVD doesn't use.
fn comes_and_goes(id: u16) -> bool {
    id < 0x80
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
        match steady_pack(source, mid, top)? {
            Some(pack) if time(pieces, pack.at, pack.scr) <= ticks => low = pack.at,
            _ => top = mid,
        }
    }
    Ok(low)
}

/// Where the clock starts again between two packs, the second's reference before the first's:
/// the first pack after the restart, or the second where no pack is near to tell.
fn bisect<S: Source + ?Sized>(source: &S, mut low: Mark, high: Mark) -> Result<u64, Error> {
    let mut found = high.at;
    // No pack starts between `top` and `found`.
    let mut top = high.at;
    while top.saturating_sub(low.at) > 1 {
        let mid = low.at + (top - low.at) / 2;
        let near = mid.saturating_add(REACH);
        match steady_pack(source, mid, top.min(near))? {
            Some(pack) if went_back(low.scr, pack.scr) => (found, top) = (pack.at, mid),
            Some(pack) => low = pack,
            None if near < top => break,
            None => top = mid,
        }
    }
    Ok(found)
}

/// Each stream's first presentation time from byte `from` on.
fn first_times<S: Source + ?Sized>(source: &S, from: u64) -> Result<Vec<(u16, u64)>, Error> {
    let mut first: Vec<(u16, u64)> = Vec::new();
    walk(source, from, from.saturating_add(AROUND), |unit, _| {
        if let Unit::Packet(p) = unit
            && let Some(pts) = p.pts
            && first.iter().all(|f| f.0 != p.id)
        {
            first.push((p.id, pts));
        }
        Ok(ControlFlow::Continue(()))
    })?;
    Ok(first)
}

/// The earliest of `times`.
fn earliest(times: &[(u16, u64)]) -> Option<u64> {
    let times = times.iter().map(|t| t.1);
    times.reduce(|a, b| if ahead(a, b) < 0 { b } else { a })
}

/// Where on the timeline what's shown and heard of `piece` ends, before byte `to`: each
/// stream's latest time and the least time between two of its packets, a frame of video or a
/// packet of audio. Those that come and go aren't counted.
fn end_time<S: Source + ?Sized>(source: &S, piece: &Piece, to: u64) -> Result<Option<i64>, Error> {
    // Each stream's number, latest time, last packet's time, and least step between two.
    let mut streams: Vec<(u16, i64, i64, Option<u64>)> = Vec::new();
    let from = to.saturating_sub(AROUND).max(piece.start);
    walk(source, from, to, |unit, _| {
        if let Unit::Packet(p) = unit
            && let Some(pts) = p.pts
            && !comes_and_goes(p.id)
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
