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
use crate::plain::{Counts, FLAGGED, Near};
use crate::simd::{Level, Lines};

/// The counts of a share of a plane's lines, and of the line on either side of them, so that no share
/// needs another's.
#[derive(Debug, Clone, Default)]
pub(crate) struct Standing {
    counts: Vec<u8>,
    /// For each [`FLAGGED`] samples of each line, whether any is held for still.
    flags: Vec<bool>,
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

    /// The counts of `lines` lines of `wide` samples, `missing` being the first one missing of the picture:
    /// those in `before`, or none yet.
    pub(crate) fn of(
        lines: Range<usize>,
        (wide, missing): (usize, usize),
        before: &[Self],
    ) -> Self {
        let mut of = Self {
            counts: vec![0; (lines.len() + 2) * wide],
            flags: vec![false; (lines.len() + 2) * wide.div_ceil(FLAGGED)],
            lines,
        };
        let first = of.lines.start as isize - 1;
        for y in (first..).take(of.lines.len() + 2) {
            // A share counts the lines it makes and those beside them: one it only has room for, as at the
            // end of a share of a single line, says nothing.
            let made = |of: &Self, y| y % 2 == missing && of.lines.contains(&y);
            let counted = |of: &&Self| {
                let mut near = (y - 1..=y + 1).filter_map(|y| usize::try_from(y).ok());
                near.any(|y| made(of, y))
            };
            let was = before.iter().filter(counted).map(|held| held.line(y, wide));
            if let (Some((each, flags)), Some(to)) = (
                was.into_iter().find(|(each, _)| each.len() == wide),
                of.line_mut(y, wide),
            ) {
                to.each.copy_from_slice(each);
                to.flags.copy_from_slice(flags);
            }
        }
        of
    }

    /// Where line `y` is in rows of `wide`.
    fn place(&self, y: isize, wide: usize) -> Option<Range<usize>> {
        let line = usize::try_from(y + 1 - self.lines.start as isize).ok()?;
        Some(line * wide..(line + 1) * wide)
    }

    /// The counts of line `y` and its flags; nothing where there is no such line.
    fn line(&self, y: isize, wide: usize) -> (&[u8], &[bool]) {
        let each = self.place(y, wide).and_then(|at| self.counts.get(at));
        let flags = self.place(y, wide.div_ceil(FLAGGED));
        let flags = flags.and_then(|at| self.flags.get(at));
        (each.unwrap_or_default(), flags.unwrap_or_default())
    }

    fn line_mut(&mut self, y: isize, wide: usize) -> Option<Counts<'_>> {
        let each = self.place(y, wide)?;
        let flags = self.place(y, wide.div_ceil(FLAGGED))?;
        Some(Counts {
            each: self.counts.get_mut(each)?,
            flags: self.flags.get_mut(flags)?,
        })
    }

    /// Counts what stands out in the missing line at `place` and the ones beside it, `apart` being how
    /// far the two pictures `now` and `before` are on the five lines around it, each padded.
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
            if let Some(counts) = self.line_mut(y, now.wide) {
                let around = [now.line(y - 1), now.line(y + 1)];
                S::stand(level, apart, [before.line(y), now.line(y)], around, counts);
            }
        }
    }

    /// Has `moved` say that what has stood still for long enough in the missing line at `place` does,
    /// and gives `near`, with `held` for the lines above and below where any does.
    pub(crate) fn hold<'h, S: Lines>(
        &self,
        level: Level,
        Place { y, .. }: Place,
        near: &Near<'h, S>,
        (moved, held): (&mut [u8], &'h mut Held),
    ) -> Near<'h, S> {
        let wide = moved.len();
        let lines = [y - 1, y, y + 1].map(|y| self.line(y, wide));
        // A look at all of them is quicker than at each until one is.
        let flags = lines.iter().flat_map(|(_, flags)| *flags);
        if !flags.fold(false, |any, flag| any | flag) {
            return *near;
        }
        let counts = lines.map(|(each, _)| each);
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
