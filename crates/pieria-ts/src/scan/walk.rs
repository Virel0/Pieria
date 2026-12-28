//! Going from packet to packet through a file, whole or from anywhere in it.
//!
//! Packets lie at multiples of their length, unless bytes were lost or added before them, as in
//! a damaged download. So where they lie is settled anew at every [`STRETCH`] packets' length
//! of the file, from the bytes there alone, and within such a stretch where they stop following
//! one another. A walk from anywhere starts at the stretch it is in, and so comes to the packets
//! a walk from the file's start comes to.

use std::ops::ControlFlow;

use pieria_core::{Error, Source};

use super::fill;
use crate::TransportStream;
use crate::packet::{self, PACKET, Packet, SYNC};

/// How many packets long a stretch is: a few kilobytes, as a walk from anywhere may read one
/// more.
const STRETCH: usize = 32;
/// How many packets' length past a stretch settles where the next one's packets start, with the
/// last packet of this one.
const PAST: usize = 4;
/// How many packets must follow one another where they don't lie at a multiple of their length.
const IN_A_ROW: usize = 3;

/// How many stretches [`walk`] reads from the source at once.
pub(super) const MANY: usize = 16;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Framing {
    pub(super) size: usize,
    pub(super) prefix: usize,
}

impl Framing {
    /// The framing of a stream already read.
    pub(crate) fn of(ts: &TransportStream) -> Self {
        Self {
            size: usize::try_from(ts.packet_size).unwrap_or(PACKET).max(1),
            prefix: usize::try_from(ts.prefix).unwrap_or(0),
        }
    }

    /// Whether a packet's sync byte is where that of one `at` in `bytes` is; `None` past their
    /// end.
    #[inline]
    fn synced(self, bytes: &[u8], at: usize) -> Option<bool> {
        bytes.get(at + self.prefix).map(|&b| b == SYNC)
    }

    /// The first place in `places` of `bytes` where [`IN_A_ROW`] packets follow one another.
    fn run(self, bytes: &[u8], mut places: std::ops::Range<usize>) -> Option<usize> {
        places
            .find(|&at| (0..IN_A_ROW).all(|i| self.synced(bytes, at + i * self.size) == Some(true)))
    }

    /// Where the packets of the stretch `at` in `bytes` start: there, if they follow one another
    /// from there as far as the file goes, or else where they do within a packet's length; there
    /// too if they don't.
    fn start(self, bytes: &[u8], at: usize) -> usize {
        let there = (0..IN_A_ROW).all(|i| self.synced(bytes, at + i * self.size) != Some(false));
        if there {
            return at;
        }
        self.run(bytes, at + 1..at + self.size).unwrap_or(at)
    }
}

/// Calls `each` with every packet whose start lies between `from` and `to` (and the offset of
/// its first byte, prefix included), until it says to stop; with that `from` lies in too. Packets
/// that have lost their sync byte are stepped over, as a damaged recording may hold some, and
/// where bytes were lost or added the packets are found again after them.
pub(crate) fn walk<S: Source + ?Sized>(
    source: &S,
    framing: Framing,
    from: u64,
    to: u64,
    each: impl FnMut(Packet<'_>, u64) -> Result<ControlFlow<()>, Error>,
) -> Result<(), Error> {
    walk_by(source, (framing, MANY), from, to, each)
}

/// [`walk`], reading so many stretches at once.
pub(super) fn walk_by<S: Source + ?Sized>(
    source: &S,
    (framing, stretches): (Framing, usize),
    from: u64,
    to: u64,
    mut each: impl FnMut(Packet<'_>, u64) -> Result<ControlFlow<()>, Error>,
) -> Result<(), Error> {
    let stretch = framing.size * STRETCH;
    let mut block = vec![0; stretch * stretches + framing.size * PAST];
    let mut at = from / stretch as u64 * stretch as u64;
    while at < to {
        let have = fill(source, at, &mut block)?;
        let bytes = block.get(..have).unwrap_or_default();
        for first in (0..stretch * stretches).step_by(stretch) {
            if first >= have {
                return Ok(());
            }
            let next = first + stretch;
            let places = framing.start(bytes, first)..framing.start(bytes, next).min(have);
            let mut each = |p: Packet<'_>, place: usize, next: usize| {
                let (offset, next) = (at + place as u64, at.saturating_add(next as u64));
                if offset >= to {
                    return Ok(ControlFlow::Break(()));
                }
                if next <= from {
                    return Ok(ControlFlow::Continue(()));
                }
                each(p, offset)
            };
            if one_stretch(framing, bytes, (at, places), &mut each)?.is_break() {
                return Ok(());
            }
        }
        at = at.saturating_add((stretch * stretches) as u64);
    }
    Ok(())
}

/// Calls `each` with every packet that starts in `places` of `bytes`, which are those from byte
/// `at` of the file on, with its place and that of what follows it.
#[inline]
fn one_stretch(
    framing: Framing,
    bytes: &[u8],
    (at, places): (u64, std::ops::Range<usize>),
    each: &mut impl FnMut(Packet<'_>, usize, usize) -> Result<ControlFlow<()>, Error>,
) -> Result<ControlFlow<()>, Error> {
    let end = places.end;
    let mut place = places.start;
    // Whether packets may follow one another somewhere in the rest of the stretch.
    let mut may_run = true;
    while place < end
        && let Some(raw) = bytes.get(place..place + framing.size)
    {
        let mut next = place + framing.size;
        let body = raw.get(framing.prefix..).unwrap_or_default();
        let body_at = at.saturating_add((place + framing.prefix) as u64);
        if let Ok(p) = packet::parse(body, body_at) {
            if each(p, place, next.min(end))?.is_break() {
                return Ok(ControlFlow::Break(()));
            }
        } else if may_run
            && framing.synced(bytes, place) == Some(false)
            && framing.synced(bytes, next) == Some(false)
        {
            match framing.run(bytes, place + 1..end) {
                Some(found) => next = found,
                None => may_run = false,
            }
        }
        place = next;
    }
    Ok(ControlFlow::Continue(()))
}

#[cfg(test)]
mod tests;
