//! Where decoded blocks go: through the container's trim, which drops an encoder's delay at the
//! start and its padding at the end, to the caller.

use std::cell::Cell;
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicU64, Ordering};

use pieria_core::Error;
use pieria_core::audio::{Block, FloatBlock};
use pieria_pcm::Audio;

/// The caller's function, given each block and the speaker of each of its channels.
pub(crate) type Each<'a> = dyn FnMut(&Audio<'_>, &[u32]) -> Result<ControlFlow<()>, Error> + 'a;

/// Samples per channel to drop at the start, and how many to keep after them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Trim {
    /// Dropped first.
    pub(crate) skip: u64,
    /// Kept after them; `None` keeps the rest.
    pub(crate) keep: Option<u64>,
}

/// Hands blocks to the caller through a [`Trim`], counting what it hands out.
pub(crate) struct Sink<'a, 'f> {
    each: &'a mut Each<'f>,
    trim: Trim,
    /// Samples per channel handed out.
    pub(crate) samples: u64,
    /// Whether the caller, or the trim's end, has stopped the stream.
    pub(crate) stopped: bool,
    /// Samples per channel to drop from the end of the next block, and the most of it to keep.
    tail: u64,
    most: Option<u64>,
    /// The rate the trim and cuts count samples at, where the decoded rate may differ from it,
    /// and once the first block came, the two: (decoded, counted).
    counted_at: Option<u32>,
    ratio: Option<(u64, u64)>,
    ints: Vec<i32>,
    floats: Vec<f32>,
    /// Where the next decoded sample sits on the stream's timeline, in samples at the decoded
    /// rate, once the first block came; the trim's start counts before 0.
    position: Option<i64>,
    /// The container's word on where the next block starts, from [`place`](Sink::place).
    placed: Option<Placed>,
    /// Where the next block can start, by every placed block since the last gap, as the samples
    /// decoded since each moved it: the range their times allow, at the decoded rate.
    bounds: Option<(f64, f64)>,
    /// Where the position of each block's first handed-out sample is told, if anywhere.
    told: Option<&'a Cell<i64>>,
    /// Where frames handed out with part of their audio damaged are counted, if anywhere.
    damaged: Option<&'a AtomicU64>,
    /// The first block's time, in ticks of a clock with that many ticks a second, where the
    /// container gives a time rather than a sample.
    timed: Option<(i128, u64)>,
    /// The time a transport stream states for the next block, and where each block's is told, if
    /// anywhere.
    stated: Option<u64>,
    stated_told: Option<&'a Cell<Option<u64>>>,
}

/// Where a container says a block starts, at the rate it counts samples at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Placed {
    /// The sample, on the stream's timeline, as exactly as the container's time gives it.
    pub(crate) at: f64,
    /// How far the container's time may be from the sample's: a tick, as a muxer may round a
    /// time twice (the frame's and the codec delay's), or 0 for times in samples.
    pub(crate) within: f64,
    /// For codecs whose frames all last the same, a sample a frame starts at (the track's first
    /// block's): where the range the times allow holds one frame's start, that is the block's
    /// place, however the times round.
    pub(crate) frames_from: Option<f64>,
}

impl<'a, 'f> Sink<'a, 'f> {
    pub(crate) fn new(each: &'a mut Each<'f>, trim: Trim) -> Self {
        Self {
            each,
            trim,
            samples: 0,
            stopped: false,
            tail: 0,
            most: None,
            counted_at: None,
            ratio: None,
            ints: Vec::new(),
            floats: Vec::new(),
            position: None,
            placed: None,
            bounds: None,
            told: None,
            timed: None,
            damaged: None,
            stated: None,
            stated_told: None,
        }
    }

    /// Counts in `counter` each frame handed out with part of its audio damaged
    /// ([`Sink::damaged`]).
    pub(crate) fn count_damage(&mut self, counter: &'a AtomicU64) {
        self.damaged = Some(counter);
    }

    /// Says that the frame about to be handed out came with part of its audio damaged, left
    /// silent where the rest was kept, as a DTS frame's damaged extension is.
    pub(crate) fn damaged(&mut self) {
        if let Some(counter) = self.damaged {
            counter.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Tells `cell` the position on the stream's timeline of each block's first sample handed
    /// out, just before the block goes to the caller.
    pub(crate) fn tell(&mut self, cell: &'a Cell<i64>) {
        self.told = Some(cell);
    }

    /// Tells `cell` the time stated for each block ([`Sink::state`]), just before the block goes to
    /// the caller.
    pub(crate) fn tell_stated(&mut self, cell: &'a Cell<Option<u64>>) {
        self.stated_told = Some(cell);
    }

    /// Says when the next block is shown, as a transport stream's packet states it, in ticks of its
    /// clock.
    pub(crate) fn state(&mut self, pts: u64) {
        self.stated = Some(pts);
    }

    /// Says where the next block starts on the stream's timeline. A block's position is the
    /// middle of what its time and every placed block's before it (moved on by the samples
    /// decoded since) allow, so times coarser than a sample, as Matroska's milliseconds, narrow
    /// down to it; a block whose time can't follow on from those before (a packet that didn't
    /// decode, a gap) starts the narrowing again.
    pub(crate) fn place(&mut self, placed: Placed) {
        self.placed = Some(placed);
    }

    /// Says the first block plays at `ticks` of a clock with `per_second` ticks a second: its
    /// position is that time at the rate it decodes at.
    pub(crate) fn place_at_time(&mut self, ticks: impl Into<i128>, per_second: u64) {
        self.timed = Some((ticks.into(), per_second.max(1)));
    }

    /// The position of the block of `len` samples at `rate` about to be handed out.
    fn position_of(&mut self, len: u64, rate: u32) -> i64 {
        let counted = self.position;
        if let (None, Some((ticks, per_second))) = (counted, self.timed) {
            let at = (ticks * i128::from(rate) + i128::from(per_second / 2))
                .div_euclid(i128::from(per_second));
            return i64::try_from(at).unwrap_or(i64::MAX);
        }
        let Some(placed) = self.placed.take() else {
            return counted.unwrap_or_else(|| -(self.trim.skip.min(i64::MAX as u64) as i64));
        };
        let ratio = match self.ratio {
            Some((decoded, counted)) if counted > 0 => decoded as f64 / counted as f64,
            _ => 1.0,
        };
        let (lo, hi) = (
            (placed.at - placed.within) * ratio,
            (placed.at + placed.within) * ratio,
        );
        let (lo, hi) = match self.bounds {
            Some((was_lo, was_hi)) if was_lo.max(lo) <= was_hi.min(hi) + 1e-6 => {
                (was_lo.max(lo), was_hi.min(hi))
            }
            _ => (lo, hi),
        };
        let len = len as f64;
        self.bounds = Some((lo + len, hi + len));
        if let Some(from) = placed.frames_from.filter(|_| len > 0.0) {
            let from = from * ratio;
            let (first, last) = (((lo - from) / len).ceil(), ((hi - from) / len).floor());
            if first == last {
                let at = from + first * len;
                self.bounds = Some((at + len, at + len));
                return at.round() as i64;
            }
        }
        ((lo + hi) / 2.0).round() as i64
    }

    /// Drops `samples` samples per channel from the end of the next block, and keeps at most
    /// `most` of it: a container's word that the packet being decoded ends in padding, or how
    /// long it lasts.
    pub(crate) fn cut_next(&mut self, samples: u64, most: Option<u64>) {
        self.tail = samples;
        self.most = most;
    }

    /// Says that the trim and the cuts count samples at `rate`, which the decoded blocks may
    /// not have: as HE-AAC's SBR doubles a core rate the container gives. The first block's
    /// rate then scales them all.
    pub(crate) fn counted_at(&mut self, rate: u32) {
        self.counted_at = Some(rate);
    }

    /// `samples` counted at the container's rate, at the decoded rate.
    fn scaled(&self, samples: u64) -> u64 {
        match self.ratio {
            Some((decoded, counted)) if decoded != counted => {
                let n = u128::from(samples) * u128::from(decoded) / u128::from(counted.max(1));
                u64::try_from(n).unwrap_or(u64::MAX)
            }
            _ => samples,
        }
    }

    /// Hands out what the trim keeps of `audio`, whose channels feed `speakers`, and says
    /// whether to go on.
    pub(crate) fn send(
        &mut self,
        audio: &Audio<'_>,
        speakers: &[u32],
    ) -> Result<ControlFlow<()>, Error> {
        if self.stopped {
            return Ok(ControlFlow::Break(()));
        }
        if let (Some(counted), None) = (self.counted_at, self.ratio) {
            let decoded = match audio {
                Audio::Int(b) => b.sample_rate,
                Audio::Float(b) => b.sample_rate,
            };
            self.ratio = Some((u64::from(decoded), u64::from(counted)));
            self.trim.skip = self.scaled(self.trim.skip);
            self.trim.keep = self.trim.keep.map(|k| self.scaled(k));
        }
        let whole = audio.len() as u64;
        let rate = match audio {
            Audio::Int(b) => b.sample_rate,
            Audio::Float(b) => b.sample_rate,
        };
        let position = self.position_of(whole, rate);
        self.position = Some(position.saturating_add(i64::try_from(whole).unwrap_or(i64::MAX)));
        let stated = self.stated.take();
        if let Some(told) = self.stated_told {
            told.set(stated);
        }
        let tail = std::mem::take(&mut self.tail);
        let tail = self.scaled(tail);
        let cut = whole - tail.min(whole);
        let most = self.most.take().map(|m| self.scaled(m));
        let len = most.map_or(cut, |most| cut.min(most));
        let dropped = self.trim.skip.min(len);
        self.trim.skip -= dropped;
        let left = self.trim.keep.map_or(u64::MAX, |k| k - self.samples.min(k));
        let taken = (len - dropped).min(left);
        if taken > 0 {
            if let Some(told) = self.told {
                told.set(position.saturating_add(dropped as i64));
            }
            let flow = if dropped == 0 && taken == whole {
                (self.each)(audio, speakers)?
            } else {
                // Both fit in `usize`, being at most the block's length.
                let (from, to) = (dropped as usize, (dropped + taken) as usize);
                let part = slice(&mut self.ints, &mut self.floats, audio, from, to);
                (self.each)(&part, speakers)?
            };
            self.samples += taken;
            if flow.is_break() {
                self.stopped = true;
            }
        }
        if self.trim.keep.is_some_and(|k| self.samples >= k) {
            self.stopped = true;
        }
        Ok(if self.stopped {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        })
    }
}

/// Samples `from` to `to` of every channel of `audio`, copied into `ints` or `floats`.
fn slice<'b>(
    ints: &'b mut Vec<i32>,
    floats: &'b mut Vec<f32>,
    audio: &Audio<'_>,
    from: usize,
    to: usize,
) -> Audio<'b> {
    match audio {
        Audio::Int(block) => {
            ints.clear();
            for c in 0..usize::from(block.channels) {
                let samples = block.channel(c).unwrap_or_default();
                ints.extend(samples.get(from..to).unwrap_or_default());
            }
            Audio::Int(Block {
                len: to - from,
                samples: ints,
                ..*block
            })
        }
        Audio::Float(block) => {
            floats.clear();
            for c in 0..usize::from(block.channels) {
                let samples = block.channel(c).unwrap_or_default();
                floats.extend(samples.get(from..to).unwrap_or_default());
            }
            Audio::Float(FloatBlock {
                len: to - from,
                samples: floats,
                ..*block
            })
        }
    }
}

#[cfg(test)]
mod tests;
