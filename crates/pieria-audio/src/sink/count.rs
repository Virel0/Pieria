//! Blocks placed by a container that stores no times, as AVI doesn't: by the numbers of its
//! samples or frames, or by the bytes that were stepped over between them.

use super::{Placed, Sink, Time};

/// How such a container's audio is counted.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Count {
    /// Where the stream's first sample sits on the file's timeline, in samples.
    pub(crate) from: f64,
    /// The rate the stream decodes at.
    pub(crate) rate: u32,
    pub(crate) by: By,
}

/// What's counted, from the stream's start.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum By {
    /// The number [stated](Sink::state) for a block is its first sample's.
    Samples,
    /// Blocks follow one another: the next starts at sample `next`, where the last one, of `len`
    /// samples, ended, or as many frames later as [`Places`] says were lost before it.
    /// What's stated is the place in the file of the chunk it's the first in.
    Blocks { next: u64, len: u64 },
}

/// What was stepped over before a frame that decodes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Lost {
    /// The frames in it, by the headers they still have, and the bytes of none of those.
    pub(crate) frames: u64,
    pub(crate) loose: usize,
    /// The bytes a frame took lately.
    pub(crate) mean: f64,
    /// The place in the file of the last frame that decoded, and its bytes: none before the first.
    pub(crate) after: (u64, usize),
    /// The place of the one that decodes next.
    pub(crate) place: u64,
}

/// Says how many frames were lost where some bytes don't decode, from what the container knows.
pub(crate) trait Places {
    /// Notes that the first frame to decode in the chunk at `chunk` in the file starts at `sample`.
    fn starts(&mut self, chunk: u64, sample: u64);

    /// The frames lost, of `len` samples each, before one that would start at sample `next`
    /// if none were.
    fn lost(&mut self, lost: &Lost, next: u64, len: u64) -> u64;
}

impl<'a> Sink<'a, '_> {
    /// Has blocks placed by `count`, `places` saying what was lost between them.
    pub(crate) fn count(&mut self, count: Count, places: &'a mut dyn Places) {
        self.count = Some(count);
        self.places = Some(places);
    }

    /// Says what was stepped over since the last frame.
    pub(crate) fn stepped_over(&mut self, lost: Lost) {
        self.lost = Some(lost);
    }

    /// Says that `frames` frames were lost since the last block.
    pub(crate) fn missed(&mut self, frames: u64) {
        if let Some(count) = &mut self.count
            && let By::Blocks { next, len } = &mut count.by
        {
            *next = next.saturating_add(frames.saturating_mul(*len));
        }
    }

    /// Places the next block at what `number` counts.
    pub(super) fn numbered(&mut self, count: Count, number: u64) {
        match count.by {
            By::Samples => self.seat(count, number, true),
            By::Blocks { .. } => self.chunk = Some(number),
        }
    }

    /// Places the block of `len` samples about to be handed out where only blocks are counted.
    pub(super) fn count_block(&mut self, len: u64) {
        let (lost, chunk) = (self.lost.take(), self.chunk.take());
        let Some(count) = self.count else { return };
        if let By::Blocks { next, len: last } = count.by {
            let mut at = next;
            if let Some(places) = self.places.as_deref_mut() {
                if let Some(lost) = lost {
                    let frames = places.lost(&lost, next, last);
                    at = next.saturating_add(frames.saturating_mul(last));
                }
                if let Some(chunk) = chunk {
                    places.starts(chunk, at);
                }
            }
            self.seat(count, at, false);
            let next = at.saturating_add(len);
            let by = By::Blocks { next, len };
            self.count = Some(Count { by, ..count });
        }
    }

    /// Places the next block at sample `at` of the stream, as its number there says where
    /// `stated`, or by those before it.
    fn seat(&mut self, count: Count, at: u64, stated: bool) {
        let (at, rate) = (at as f64, f64::from(count.rate.max(1)));
        self.placed = Some(Placed {
            at: count.from + at,
            within: 0.0,
            frames_from: None,
        });
        self.time = Some(Time {
            seconds: at / rate,
            within: if stated { 0.0 } else { 1.0 / rate },
            fixed: stated,
        });
    }
}
