//! Film in an interlaced stream: frames marked interlaced whose two fields are of one moment, and
//! those a telecine makes of two film frames.
//!
//! Each field's lines are laid against the other lines of the picture, a tile at a time, and how
//! far they stand out of the lines above and below says whether they belong there: a field from
//! another moment combs wherever something moves, and detail that stands out as much in the field
//! by itself isn't counted. The worst tile speaks for the picture, so that one line of text running
//! over a film keeps it from being taken for one. A field is taken only where it fits nowhere
//! badly and the one on the picture's other side in time clearly doesn't fit: where neither combs,
//! nothing tells them apart. And text that rolls by a line a field fits everywhere by chance
//! ([`only_seems`]).

use crate::Near;
use crate::lying::Mirrored;
use crate::plain::{self, Lean, TILE, Tally};
use crate::simd::{Level, Lines};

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
    // Those with a line of the field on both sides.
    let lines = (first..now.high.saturating_sub(1)).step_by(2);
    let lines: Vec<usize> = lines.filter(|&y| y > 0).collect();
    let (tiles, rest) = lines.as_chunks::<LINES>();
    let last = match rest {
        [] => None,
        _ => lines.last_chunk::<LINES>(),
    };
    for tile in tiles.iter().chain(last) {
        tallies.clear();
        tallies.resize((now.wide / TILE).max(1), Tally::default());
        for &y in tile {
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
    let tiles = || tiles.iter().chain(last);
    if belongs(after, before) && !only_seems(now, [now, other], tiles()) {
        Belongs::After
    } else if matches!(near, Near::Before(_))
        && belongs(before, after)
        // Two fields on from a picture, its missing lines are further away than its own.
        && !only_seems(other, [now, other], tiles())
    {
        Belongs::Before
    } else {
        Belongs::Neither
    }
}

/// Whether the missing lines of `field`, one of the two pictures, only seem to belong to the first
/// picture's others. Text that rolls by exactly a line from one field to the next never combs: each of
/// its lines looks like the one above it, or each like the one below. A frame's own lines lie between
/// those around them, or are like the one above about as often as like the one below.
///
/// Only places that move from the one picture to the other say anything, and only tiles where lines are
/// both lighter and darker than their neighbours: a picture's edge at a black bar leans one way too.
fn only_seems<'t, S: Lines>(
    field: Mirrored<'_, S>,
    [now, other]: [Mirrored<'_, S>; 2],
    tiles: impl Iterator<Item = &'t [usize; LINES]>,
) -> bool {
    let (mut all, mut like_above, mut like_below) = (0_u32, 0_u32, 0_u32);
    let mut leans = Vec::new();
    for tile in tiles {
        leans.clear();
        leans.resize((now.wide / TILE).max(1), Lean::default());
        for &y in tile {
            let y = y as isize;
            let [now, other] = [now, other].map(|of| [y - 1, y, y + 1].map(|y| of.line(y)));
            plain::lean(field.line(y), now, other, &mut leans);
        }
        for lean in &leans {
            let [above, below] = [lean.above, lean.below].map(|[over, under]| over + under);
            let both = |[over, under]: [u32; 2]| over.min(under) >= COMBS / 4;
            all += u32::from(above.max(below) >= COMBS);
            like_above += u32::from(above * 4 < below && both(lean.below));
            like_below += u32::from(below * 4 < above && both(lean.above));
        }
    }
    let (most, least) = (like_above.max(like_below), like_above.min(like_below));
    most > 4 * least && most * 8 > all
}
