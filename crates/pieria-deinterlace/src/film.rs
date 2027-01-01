//! Film in an interlaced stream: frames marked interlaced whose two fields are of one moment, and
//! those a telecine makes of two film frames.
//!
//! Each field's lines are laid against the other lines of the picture, a tile at a time, and how
//! far they stand out of the lines above and below says whether they belong there: a field from
//! another moment combs wherever something moves, and detail that stands out as much in the field
//! by itself isn't counted. The worst tile speaks for the picture, so that one line of text running
//! over a film keeps it from being taken for one. A field is taken only where it fits nowhere
//! badly and the one on the picture's other side in time clearly doesn't fit: where neither combs,
//! nothing tells them apart.

use crate::plain::{TILE, Tally};
use crate::simd::{Level, Lines};
use crate::{Mirrored, Near};

/// The missing lines a tile holds.
const LINES: usize = 8;

/// The movement a tile needs to say anything: two steps of 8 bits a sample.
const STILL: u32 = 512;

/// The most the field that belongs may stand out in any tile, and the least the other must
/// somewhere, in steps of 8 bits added up over a tile: half a step and four a sample.
const FITS: u32 = 128;
const COMBS: u32 = 1024;
/// How many times more the other must stand out.
const TIMES: u32 = 16;

/// What the missing lines of a picture are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Belongs {
    /// Of the moment of those it has: it's whole.
    After,
    /// Those of the picture before are.
    Before,
    /// Neither, or nothing says.
    Neither,
}

/// What the missing lines of `now`, every other one from `first` on, are. `tallies` is room.
pub(crate) fn belongs<S: Lines>(
    at: Level,
    (now, near): (Mirrored<'_, S>, Near<Mirrored<'_, S>>),
    first: usize,
    tallies: &mut Vec<Tally>,
) -> Belongs {
    let other = match near {
        Near::Before(other) | Near::After(other) => other,
        Near::Alone => return Belongs::Neither,
    };
    let (mut after, mut before) = (0, 0);
    let lines: Vec<usize> = (first..now.high).step_by(2).collect();
    for tiles in lines.as_chunks::<LINES>().0 {
        tallies.clear();
        tallies.resize((now.wide / TILE).max(1), Tally::default());
        for &y in tiles {
            let y = y as isize;
            let own = [now.line(y - 3), now.line(y - 1), now.line(y + 1)];
            S::tally(at, own, [other.line(y), now.line(y)], tallies);
        }
        for tally in tallies.iter().filter(|t| t.moved >= STILL) {
            after = tally.after.saturating_sub(tally.own).max(after);
            before = tally.before.saturating_sub(tally.own).max(before);
        }
        if after >= FITS && before >= FITS {
            return Belongs::Neither;
        }
    }
    let belongs = |this: u32, that: u32| this < FITS && that >= COMBS.max(TIMES * this);
    if belongs(after, before) {
        Belongs::After
    } else if matches!(near, Near::Before(_)) && belongs(before, after) {
        // Two fields on from a picture, its missing lines are further away than its own.
        Belongs::Before
    } else {
        Belongs::Neither
    }
}
