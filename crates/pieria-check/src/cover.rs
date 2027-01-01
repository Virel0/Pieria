//! Which parts of a passage its sound came for. What a decoder steps over leaves no trace but the
//! time it didn't fill, at the passage's edges as well as between two blocks, and nothing may be
//! said of what wasn't heard.

use std::ops::Range;

/// This many milliseconds without sound are a hole: a little less than the shortest frame that can
/// be missing, which lasts 20 ms, as the one that it starts in may be touched. Shorter ones are how
/// some writers round times.
const HOLE_MS: usize = 19;

/// How much later than the film a track may start, and how much earlier end.
const TAIL_MS: u64 = 1000;

/// The milliseconds of a passage that blocks touched.
pub(crate) struct Cover {
    came: Vec<bool>,
    /// Whether sound came from before the passage, and from after it.
    before: bool,
    after: bool,
}

impl Cover {
    /// Of a passage of `length_ms`.
    pub(crate) fn new(length_ms: u64) -> Self {
        Self {
            came: vec![false; usize::try_from(length_ms).unwrap_or(0)],
            before: false,
            after: false,
        }
    }

    /// Notes a block of `len` samples at `rate` that starts `place` samples into the passage.
    pub(crate) fn add(&mut self, place: i64, len: usize, rate: u32) {
        if len == 0 {
            return;
        }
        let end = place.saturating_add(i64::try_from(len).unwrap_or(i64::MAX));
        let ms = |sample: i64| i128::from(sample) * 1000 / i128::from(rate.max(1));
        let length = self.came.len() as i128;
        self.before |= place < 0;
        self.after |= ms(end) >= length;
        let from = ms(place.max(0)).min(length) as usize;
        let to = (ms(end.max(0).saturating_sub(1)) + 1).clamp(0, length) as usize;
        if end > 0 {
            for slot in self.came.get_mut(from..to).unwrap_or_default() {
                *slot = true;
            }
        }
    }

    /// The stretches nothing came for, in ms from the passage's start.
    pub(crate) fn holes(&self) -> Vec<Range<usize>> {
        let mut holes: Vec<Range<usize>> = Vec::new();
        for (i, _) in self.came.iter().enumerate().filter(|(_, came)| !**came) {
            match holes.last_mut() {
                Some(last) if last.end == i => last.end = i + 1,
                _ => holes.push(i..i + 1),
            }
        }
        holes.retain(|hole| hole.len() >= HOLE_MS);
        holes
    }

    /// Whether its end is a hole with nothing after it.
    pub(crate) fn open(&self) -> bool {
        let length = self.came.len();
        !self.after && self.holes().last().is_some_and(|h| h.end == length)
    }

    /// Whether sound is missing from among what came: there was some on both sides of a hole.
    pub(crate) fn broken(&self) -> bool {
        let length = self.came.len();
        self.holes().iter().any(|hole| {
            (hole.start > 0 || self.before)
                && (hole.end < length || self.after)
                && hole.len() < length
                || hole.len() == length && self.before && self.after
        })
    }

    /// Whether an edge of the passage wasn't heard with nothing to say why: none came from beyond
    /// it. The passage starts `since_ms` into the film, and `left_ms` is how much of that there is
    /// from there on, if that's known.
    pub(crate) fn unheard(&self, since_ms: u64, left_ms: Option<u64>) -> bool {
        let length = self.came.len();
        self.holes().iter().any(|hole| {
            let starts = since_ms.saturating_add(hole.end as u64) <= TAIL_MS;
            let early = hole.start == 0 && !self.before && !starts;
            let ends = left_ms.map(|left| left.saturating_sub(TAIL_MS));
            let over = ends.is_none_or(|ends| hole.start as u64 >= ends);
            early || (hole.end == length && !self.after && !over)
        })
    }
}

#[cfg(test)]
mod tests;
