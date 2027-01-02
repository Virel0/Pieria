//! Detail that stands still while the picture moves around it, as a channel's logo does in most of
//! television (`docs/decisions/deinterlacing.md`).
//!
//! One look at two pictures can't tell a logo's stroke from one of text running by that happens to
//! match, so how many pictures in a row a sample stood out is counted. It stands out where the two
//! pictures' mean is further from the lines above and below than anything around it moved: then
//! no movement accounts for it. A logo goes on doing that, and text that moves doesn't. Once it has for
//! long enough ([`plain::STANDS`]), the sample is woven whatever moves beside it, and what moves beside
//! it isn't made of the logo's own lines.

use std::ops::Range;

use crate::lying::Mirrored;
use crate::plain::Near;
use crate::simd::{Level, Lines};

/// The counts of a share of a plane's lines, and of the line on either side of them, so that no share
/// needs another's.
#[derive(Debug, Clone, Default)]
pub(crate) struct Standing {
    counts: Vec<u8>,
    /// The lines of the share.
    lines: Range<usize>,
}

/// Room for the lines above and below a missing one, without what stands still on one of them alone.
#[derive(Debug, Clone, Default)]
pub(crate) struct Held {
    pub(crate) eight: [Vec<u8>; 2],
    pub(crate) ten: [Vec<[u8; 2]>; 2],
}

/// Where a missing line is: its place, and whether the one before it wasn't made just before.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Place {
    pub(crate) y: isize,
    pub(crate) first: bool,
}

impl Standing {
    /// Whether these are the counts of `lines`, `wide` samples each.
    pub(crate) fn holds(&self, lines: &Range<usize>, wide: usize) -> bool {
        self.lines == *lines && self.counts.len() == (lines.len() + 2) * wide
    }

    /// The counts of `lines` lines of `wide` samples: those in `before`, or none yet.
    pub(crate) fn of(lines: Range<usize>, wide: usize, before: &[Self]) -> Self {
        let mut counts = vec![0; (lines.len() + 2) * wide];
        let first = lines.start as isize - 1;
        for (y, row) in (first..).zip(counts.chunks_exact_mut(wide.max(1))) {
            // A share has its own lines' counts, and of those on either side what it needs itself.
            let own = |of: &&Self| usize::try_from(y).is_ok_and(|y| of.lines.contains(&y));
            let of = before.iter().filter(own).chain(before);
            if let Some(was) = of
                .filter(|of| !of.lines.is_empty())
                .find_map(|of| of.line(y, wide))
            {
                row.copy_from_slice(was);
            }
        }
        Self { counts, lines }
    }

    /// Where the counts of line `y` are.
    fn place(&self, y: isize, wide: usize) -> Range<usize> {
        let line = usize::try_from(y + 1 - self.lines.start as isize);
        // Past the end where there is no such line.
        let start = line.map_or(self.counts.len(), |line| line * wide);
        start..start + wide
    }

    fn line(&self, y: isize, wide: usize) -> Option<&[u8]> {
        self.counts.get(self.place(y, wide))
    }

    /// Counts what stands out in the missing line at `place` and the ones beside it, `apart` being how
    /// far the two pictures `now` and `before` are around each sample of the five lines around it.
    pub(crate) fn count<S: Lines>(
        &mut self,
        level: Level,
        Place { y, first }: Place,
        [now, before]: [Mirrored<'_, S>; 2],
        [a, b, c, d, e]: [&[u8]; 5],
    ) {
        // The line above was the one below the missing line before this.
        let lines = [(y - 1, [a, b, c]), (y, [b, c, d]), (y + 1, [c, d, e])];
        for (y, apart) in lines.into_iter().skip(usize::from(!first)) {
            let place = self.place(y, now.wide);
            if let Some(counts) = self.counts.get_mut(place) {
                let around = [now.line(y - 1), now.line(y + 1)];
                S::stand(level, apart, [before.line(y), now.line(y)], around, counts);
            }
        }
    }

    /// Has `moved` say that what has stood still for long enough in the missing line at `place` does,
    /// and gives `near` with `held` for the lines above and below.
    pub(crate) fn hold<'h, S: Lines>(
        &self,
        level: Level,
        Place { y, .. }: Place,
        near: &Near<'h, S>,
        (moved, held): (&mut [u8], &'h mut Held),
    ) -> Near<'h, S> {
        let wide = moved.len();
        let counts = [y - 1, y, y + 1].map(|y| self.line(y, wide).unwrap_or(&[]));
        let [far_above, above, below, far_below] = near.own;
        let [held_above, held_below] = S::held(held);
        for (held, line) in [(&mut *held_above, above), (&mut *held_below, below)] {
            held.clear();
            held.extend_from_slice(line);
        }
        let woven = [near.before[1], near.after[1]];
        let lines = [&mut held_above[..], &mut held_below[..]];
        S::hold(level, counts, woven, moved, lines);
        Near {
            own: [far_above, held_above, held_below, far_below],
            ..*near
        }
    }
}
