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
    /// It's a frame's, each of this many samples.
    Frames(u64),
    /// Nothing is stated: a block starts at sample `next`, where the last one ended, or as much
    /// later as the bytes stepped over before it ([`Sink::stepped_over`]) would have lasted at
    /// that one's `len` samples a frame.
    Blocks { next: u64, len: u64 },
}

impl Sink<'_, '_> {
    /// Has blocks placed by `count`.
    pub(crate) fn count(&mut self, count: Count) {
        self.count = Some(count);
    }

    /// Says that `bytes` were stepped over since the last frame, which took `frame` bytes.
    pub(crate) fn stepped_over(&mut self, bytes: usize, frame: usize) {
        self.lost = (bytes.saturating_add(frame / 2) / frame.max(1)) as u64;
    }

    /// Places the next block at what `number` counts.
    pub(super) fn numbered(&mut self, count: Count, number: u64) {
        match count.by {
            By::Samples => self.seat(count, number, (0.0, true)),
            By::Frames(len) => self.seat(count, number.saturating_mul(len), (0.5, true)),
            By::Blocks { .. } => {}
        }
    }

    /// Places the block of `len` samples about to be handed out where only blocks are counted.
    pub(super) fn count_block(&mut self, len: u64) {
        let lost = std::mem::take(&mut self.lost);
        let Some(count) = self.count else { return };
        if let By::Blocks { next, len: last } = count.by {
            let at = next.saturating_add(lost.saturating_mul(last));
            self.seat(count, at, (1.0, false));
            let next = at.saturating_add(len);
            let by = By::Blocks { next, len };
            self.count = Some(Count { by, ..count });
        }
    }

    /// Places the next block at sample `at` of the stream, which its time may be `within`
    /// samples off; `fixed` where the codec's frames all last the same.
    fn seat(&mut self, count: Count, at: u64, (within, fixed): (f64, bool)) {
        let (at, rate) = (at as f64, f64::from(count.rate.max(1)));
        self.placed = Some(Placed {
            at: count.from + at,
            within: 0.0,
            frames_from: None,
        });
        self.time = Some(Time {
            seconds: at / rate,
            within: within / rate,
            fixed,
        });
    }
}
