//! When the pictures of a transport or program stream are shown, where its clock can't be taken at its word.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io;

use pieria_remux::File;

use crate::Failure;

/// Sees that a transport or program stream's times place its pictures, and stops the run (status 4) where
/// they don't: at a second picture of one packet, as a PES packet may hold several and give a
/// time for the first alone, and where the clock starts again, as where recordings are joined.
/// Neither's time is worked out, and `pieria keyframes`, which segments are cut by, gives the times as
/// stored. An index gives every frame of the other files its time.
///
/// A picture or two may come out after ones shown later without the clock starting again: where a
/// picture's header was lost, the one held back for it comes out late. Those are placed after the
/// one before them, so that times never fall.
pub(super) struct Timed {
    /// The frames the last pictures came from; none kept for other files.
    recent: Option<VecDeque<u64>>,
    /// The latest time a picture had, the one the last picture was given, and how far that was
    /// from the one before it.
    latest: Option<i64>,
    given: i64,
    step: i64,
    /// How many pictures in a row had an earlier one.
    behind: usize,
    refused: Option<&'static str>,
}

/// The pictures remembered: more than a decoder holds back, so more than may lie between two
/// pictures of one packet.
const RECENT: usize = 64;

/// The most pictures in a row placed after the one before them, more than one lost packet makes
/// late, and how far behind it they may be: the clock started again past either.
const BEHIND: usize = 3;
const BEHIND_NS: i64 = 2_000_000_000;

/// Tells when each picture is placed, as the sink does with a [`Timed`] of its own, for pictures asked
/// about once each in the order they are handed on; `stored` gives the time of a frame's. What that one
/// refuses is the sink's to say.
pub(super) fn placed(
    timed: Timed,
    stored: impl Fn(u64) -> Option<i64> + 'static,
) -> crate::gpu_decode::hosted::Times {
    let timed = RefCell::new(timed);
    Box::new(move |tag| {
        let ns = stored(tag?)?;
        Some(timed.borrow_mut().rising(ns).unwrap_or(ns))
    })
}

impl Timed {
    pub(super) fn new(file: &File<'_>) -> Self {
        Self {
            recent: super::super::reading::clocked(file).then(VecDeque::new),
            latest: None,
            given: 0,
            step: 0,
            behind: 0,
            refused: None,
        }
    }

    /// Notes a picture of the frame numbered `tag`.
    pub(super) fn once(&mut self, tag: Option<u64>) -> io::Result<()> {
        let (Some(recent), Some(tag)) = (self.recent.as_mut(), tag) else {
            return Ok(());
        };
        if recent.contains(&tag) {
            return self.refuse(
                "a transport stream with several pictures to a packet, all but one untimed",
            );
        }
        if recent.len() == RECENT {
            recent.pop_front();
        }
        recent.push_back(tag);
        Ok(())
    }

    /// Notes when the picture is shown, in nanoseconds, and gives the time it's placed at.
    pub(super) fn rising(&mut self, ns: i64) -> io::Result<i64> {
        let Some(latest) = self.latest.filter(|_| self.recent.is_some()) else {
            (self.latest, self.given) = (Some(ns), ns);
            return Ok(ns);
        };
        self.behind = if ns > latest { 0 } else { self.behind + 1 };
        if self.behind > BEHIND || latest.saturating_sub(ns) > BEHIND_NS {
            return self.refuse("a file whose clock jumps back").map(|()| ns);
        }
        // Half a picture on, so that the times after it are caught up with.
        let at = if ns > self.given {
            self.step = ns - self.given;
            ns
        } else {
            self.given.saturating_add((self.step / 2).max(1))
        };
        (self.latest, self.given) = (Some(latest.max(ns)), at);
        Ok(at)
    }

    fn refuse(&mut self, what: &'static str) -> io::Result<()> {
        self.refused = Some(what);
        Err(io::Error::other(what))
    }

    /// Why the run stopped, if for this.
    pub(super) fn refused(&self) -> Option<Failure> {
        self.refused.map(|what| Failure::new(4, what))
    }
}

#[cfg(test)]
mod tests;
