//! Detail that stands still while the picture moves around it, as a channel's logo does in most of
//! television (`docs/decisions/deinterlacing.md`).
//!
//! One look at two pictures can't tell a logo's stroke from one of text running by that happens to
//! match, so how many pictures in a row a sample stood out is counted. It stands out where the two
//! pictures' mean is further from the lines above and below than anything around it moved: then
//! no movement accounts for it. A logo goes on doing that, and text that moves doesn't. Once it has for
//! long enough ([`plain::STANDS`]), the sample is woven whatever moves beside it, and what moves beside
//! it isn't made of the logo's own lines.

use crate::Mirrored;
use crate::plain::Near;
use crate::simd::{Level, Lines};

/// The counts of a share of a plane's lines, and of the line on either side of them, so that no share
/// needs another's.
#[derive(Debug, Clone, Default)]
pub(crate) struct Standing {
    counts: Vec<u8>,
    /// Whether the picture being made isn't counted.
    pub(crate) paused: bool,
}

/// The lines above and below a missing one, without what stands still on one of them alone.
pub(crate) struct Held<S> {
    above: Vec<S>,
    below: Vec<S>,
}

impl<S: Lines> Held<S> {
    /// Room for lines of `wide` samples.
    pub(crate) fn new(wide: usize) -> Self {
        let line = || vec![S::default(); wide];
        Self {
            above: line(),
            below: line(),
        }
    }
}

/// Where a missing line is: its place, its share's first line, and whether it is the first missing one
/// there.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Place {
    pub(crate) y: isize,
    pub(crate) from: isize,
    pub(crate) first: bool,
}

impl Standing {
    /// Has every count start again.
    pub(crate) fn restart(&mut self) {
        self.counts.clear();
    }

    /// Has room for `lines` lines of `wide` samples, those of the last picture unless restarted.
    pub(crate) fn room(&mut self, lines: usize, wide: usize) {
        self.counts.resize((lines + 2) * wide, 0);
    }

    /// Counts what stands out in the missing line at `place` and the ones beside it, `apart` being how
    /// far the two pictures `now` and `before` are around each sample of the five lines around it.
    pub(crate) fn count<S: Lines>(
        &mut self,
        level: Level,
        place: Place,
        [now, before]: [Mirrored<'_, S>; 2],
        [a, b, c, d, e]: [&[u8]; 5],
    ) {
        if self.paused {
            return;
        }
        let Place { y, from, first } = place;
        // The line above was the one below the missing line before this.
        let lines = [(y - 1, [a, b, c]), (y, [b, c, d]), (y + 1, [c, d, e])];
        for (y, apart) in lines.into_iter().skip(usize::from(!first)) {
            let start = (y + 1 - from) as usize * now.wide;
            if let Some(counts) = self.counts.get_mut(start..start + now.wide) {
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
        Place { y, from, .. }: Place,
        near: &Near<'h, S>,
        (moved, held): (&mut [u8], &'h mut Held<S>),
    ) -> Near<'h, S> {
        let wide = moved.len();
        let counts = [y - 1, y, y + 1].map(|y| {
            let start = (y + 1 - from) as usize * wide;
            self.counts.get(start..start + wide).unwrap_or(&[])
        });
        let [far_above, above, below, far_below] = near.own;
        held.above.copy_from_slice(above);
        held.below.copy_from_slice(below);
        let woven = [near.before[1], near.after[1]];
        let lines = [&mut held.above[..], &mut held.below[..]];
        S::hold(level, counts, woven, moved, lines);
        Near {
            own: [far_above, &held.above, &held.below, far_below],
            ..*near
        }
    }
}
