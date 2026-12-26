//! Where a block sits among a stream's frames, told from times coarser than a sample.
//!
//! Where a codec's frames all last the same, each starts a whole number of frames after the
//! first, also after a gap that lost whole ones. A block's time then names its place: at once where
//! frames last longer than the times may be off, and for shorter ones once the times of
//! [`SPANS`] whole spans of a quarter of a second agree on a single one. What's told depends on
//! those blocks alone, so a decode from midway is told what the full run is.

use pieria_audio::Timed;

use super::TOLERANCE_MS;

/// The spans whose times have to agree, and how many there are to a second.
const SPANS: usize = 2;
const PER_SECOND: f64 = 4.0;

#[derive(Debug, Default)]
pub(super) struct Grid {
    /// How many samples each block has, by the first.
    every: Option<i64>,
    /// Whether one had another number, or the container doesn't say where frames start.
    uneven: bool,
    /// Where the stream's first frame starts.
    from: f64,
    /// The samples looked at.
    count: i64,
    /// The spans done, one after the other in time, and the one under way.
    done: Vec<Span>,
    now: Option<Span>,
}

/// What the times of a stretch say, whose place in the stream is `number`.
#[derive(Debug, Clone, Copy)]
struct Span {
    number: i64,
    /// Whether the stretch was seen from its start.
    whole: bool,
    /// The least and most its blocks' places may be ahead of the count.
    ahead: (f64, f64),
}

impl Grid {
    /// Looks at the next block, of `len` samples at `rate` Hz: the sample it starts at, where its
    /// time and those before it leave a single one.
    pub(super) fn look(&mut self, len: i64, rate: u32, timed: Option<Timed>) -> Option<i64> {
        let count = self.count;
        self.count += len;
        let every = *self.every.get_or_insert(len);
        self.uneven |= len != every || every <= 0;
        let timed = timed.or_else(|| {
            // A decode's first block without a time has no place.
            self.uneven |= count == 0;
            None
        })?;
        // A container that counts samples, as AVI does PCM's, names the very one.
        if timed.within == 0.0 {
            return Some(timed.at.round() as i64);
        }
        let Some(from) = timed.frames_from.filter(|_| !self.uneven) else {
            self.uneven = true;
            return None;
        };
        self.from = from;
        let every = every as f64;
        let rate = f64::from(rate);
        if every > TOLERANCE_MS as f64 * rate / 1000.0 + timed.within {
            let at = nearest(timed.at, from, every);
            return ((at - timed.at).abs() <= timed.within + 0.5).then_some(at.round() as i64);
        }
        let ahead = timed.at - count as f64;
        let ahead = (ahead - timed.within, ahead + timed.within);
        let number = (timed.at * PER_SECOND / rate).floor() as i64;
        if let Some(now) = self.now.as_mut().filter(|s| s.number == number) {
            now.ahead = both(now.ahead, ahead);
            return None;
        }
        let last = self.now.replace(Span {
            number,
            whole: self.now.is_some(),
            ahead,
        });
        self.done.extend(last.filter(|s| s.whole));
        if last.is_some_and(|s| s.number + 1 != number) {
            self.done.clear();
        }
        let extra = self.done.len().saturating_sub(SPANS);
        self.done.drain(..extra);
        if self.done.len() < SPANS {
            return None;
        }
        // This block's own time has to agree too: it may come after a gap.
        let agreed = self.done.iter().map(|s| s.ahead).fold(ahead, both);
        // The frames that start within what's agreed on.
        let of = |ahead: f64| (count as f64 + ahead - from) / every;
        let (first, last) = ((of(agreed.0) - 1e-6).ceil(), (of(agreed.1) + 1e-6).floor());
        (first == last).then(|| (from + first * every).round() as i64)
    }

    /// Whether a frame starts at `sample`.
    pub(super) fn starts(&self, sample: i64) -> bool {
        let at = sample as f64;
        let every = self.every.filter(|_| !self.uneven);
        every.is_some_and(|every| (nearest(at, self.from, every as f64) - at).abs() < 0.5)
    }

    /// Whether no block will be told its place.
    pub(super) fn none(&self) -> bool {
        self.uneven
    }

    /// The sample a gap or a jump to `timed` leads to: the start of a frame where one's as near as
    /// two roundings may be off, so that none later looks like one by chance, and otherwise the
    /// nearest to the time.
    pub(super) fn snap(&self, timed: Timed) -> i64 {
        let on_grid = timed.frames_from.filter(|_| !self.uneven).and_then(|from| {
            let at = nearest(timed.at, from, self.every? as f64);
            ((at - timed.at).abs() <= 2.0 * timed.within).then_some(at)
        });
        on_grid.unwrap_or(timed.at).round() as i64
    }
}

/// The start of the frame nearest to `at`, of those `every` samples from `from` on.
fn nearest(at: f64, from: f64, every: f64) -> f64 {
    from + ((at - from) / every).round() * every
}

/// What two ranges share; the wrong way round where that's nothing.
fn both(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    (a.0.max(b.0), a.1.min(b.1))
}
