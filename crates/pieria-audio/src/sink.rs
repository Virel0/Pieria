//! Where decoded blocks go: through the container's trim, which drops an encoder's delay at the
//! start and its padding at the end, to the caller.

use std::cell::Cell;
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use pieria_core::Error;
use pieria_core::audio::{Block, FloatBlock};
use pieria_pcm::Audio;
use pieria_probe::Codec;

use crate::Decoded;

mod count;

pub(crate) use count::{By, Count, Lost, Places};

/// The caller's function, given each block and the speaker of each of its channels.
pub(crate) type Each<'a> = dyn FnMut(&Audio<'_>, &[u32]) -> Result<ControlFlow<()>, Error> + 'a;

/// What a decode counts of a stream's damage.
#[derive(Debug, Default)]
pub(crate) struct Harm {
    /// Frames handed out with part of their audio damaged.
    damaged: AtomicU64,
    /// Places where frames after one that decoded didn't.
    breaks: AtomicU64,
    /// Whether nothing was handed out since the last of them.
    open: AtomicBool,
}

impl Harm {
    /// What was counted as a block is handed out: of damaged frames and of breaks.
    pub(crate) fn so_far(&self) -> [u64; 2] {
        [&self.damaged, &self.breaks].map(|n| n.load(Ordering::Relaxed))
    }

    /// Goes back to what was counted when `so_far` said so: a decoder on a thread of its own may
    /// have run on past the block the caller stopped at.
    pub(crate) fn back_to(&self, [damaged, breaks]: [u64; 2]) {
        self.damaged.store(damaged, Ordering::Relaxed);
        self.breaks.store(breaks, Ordering::Relaxed);
        self.open.store(false, Ordering::Relaxed);
    }

    /// What a decode says of itself at its end.
    pub(crate) fn decoded(self, codec: Codec, samples: u64) -> Decoded {
        Decoded {
            codec,
            samples,
            damaged: self.damaged.into_inner(),
            breaks: self.breaks.into_inner(),
            ends_broken: self.open.into_inner(),
        }
    }
}

/// Samples per channel to drop at the start, and how many to keep after them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Trim {
    /// Dropped first.
    pub(crate) skip: u64,
    /// Kept after them; `None` keeps the rest.
    pub(crate) keep: Option<u64>,
}

impl Trim {
    /// Drops the codec's delay, `skip`, where reading starts at the stream's `start`: midway it's
    /// behind.
    pub(crate) fn from_start(skip: u64, start: bool) -> Self {
        Self {
            skip: if start { skip } else { 0 },
            keep: None,
        }
    }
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
    /// Where damage is counted, if anywhere.
    harm: Option<&'a Harm>,
    /// The first block's time, in ticks of a clock with that many ticks a second, where the
    /// container gives a time rather than a sample.
    timed: Option<(i128, u64)>,
    /// The time a transport stream states for the next block.
    stated: Option<u64>,
    /// The time the container gives the next block, a transport stream's first presentation time,
    /// the delay the trim drops (at the rate the trim counts at), and where each block's place by
    /// its time is told, if anywhere.
    time: Option<Time>,
    first_pts: Option<u64>,
    delay: u64,
    timed_told: Option<&'a Cell<Option<Timed>>>,
    /// How a container without times places its blocks, what was stepped over before the next one, the
    /// chunk it's the first in, and what says how many frames that was.
    count: Option<Count>,
    lost: Option<Lost>,
    chunk: Option<u64>,
    places: Option<&'a mut dyn Places>,
}

/// When a container says a block starts, from the time of the stream's first block.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Time {
    pub(crate) seconds: f64,
    /// How far the time may be from the block's: a tick of the container's clock.
    pub(crate) within: f64,
    /// Whether the codec's frames all last the same.
    pub(crate) fixed: bool,
}

impl Time {
    /// `ticks` of an MP4 track's clock, for frames that all last the same.
    pub(crate) fn of_ticks(ticks: u64, timescale: u32) -> Self {
        let timescale = f64::from(timescale.max(1));
        Self {
            seconds: ticks as f64 / timescale,
            within: 1.0 / timescale,
            fixed: true,
        }
    }
}

/// Where a block's own time in the container puts it ([`crate::each_block_timed`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Timed {
    /// Where the block's first sample handed out is shown, in samples at the block's rate after the
    /// stream's first one.
    pub at: f64,
    /// How far `at` may be from the place meant, as the container rounds its times.
    pub within: f64,
    /// For a codec whose frames all last the same, where the stream's first frame starts, on the
    /// same count: at or before 0, by the delay dropped from it.
    pub frames_from: Option<f64>,
}

impl Timed {
    /// Where the presentation time `pts` puts a block of `rate` Hz in a transport stream whose
    /// first is `first`: the shorter way round the 33-bit clock.
    #[must_use]
    pub fn by_pts(pts: u64, first: u64, rate: u32) -> Self {
        let ahead = pts.wrapping_sub(first) & ((1 << 33) - 1);
        // Both below 2^33.
        let ticks = match ahead < 1 << 32 {
            true => ahead as f64,
            false => ahead as f64 - (1u64 << 33) as f64,
        };
        let per_tick = f64::from(rate) / 90_000.0;
        Self {
            at: ticks * per_tick,
            within: per_tick,
            frames_from: None,
        }
    }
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
            harm: None,
            stated: None,
            time: None,
            first_pts: None,
            delay: 0,
            timed_told: None,
            count: None,
            lost: None,
            chunk: None,
            places: None,
        }
    }

    /// Counts in `harm` each frame handed out with part of its audio damaged
    /// ([`Sink::damaged`]), and each place the sound breaks ([`Sink::broken`]).
    pub(crate) fn count_damage(&mut self, harm: &'a Harm) {
        self.harm = Some(harm);
    }

    /// Says that frames after one that decoded didn't, if they did `break` there.
    pub(crate) fn broken(&mut self, here: bool) {
        if let Some(harm) = self.harm.filter(|_| here) {
            harm.breaks.fetch_add(1, Ordering::Relaxed);
            harm.open.store(true, Ordering::Relaxed);
        }
    }

    /// Says that the frame about to be handed out came with part of its audio damaged, left
    /// silent where the rest was kept, as a DTS frame's damaged extension is.
    pub(crate) fn damaged(&mut self) {
        if let Some(harm) = self.harm {
            harm.damaged.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Tells `cell` the position on the stream's timeline of each block's first sample handed
    /// out, just before the block goes to the caller.
    pub(crate) fn tell(&mut self, cell: &'a Cell<i64>) {
        self.told = Some(cell);
    }

    /// Says when the next block is shown, as a transport stream's packet states it, in ticks of its
    /// clock; or its number, where the container [counts](Sink::count) them.
    pub(crate) fn state(&mut self, stated: u64) {
        match self.count {
            Some(count) => self.numbered(count, stated),
            None => self.stated = Some(stated),
        }
    }

    /// Tells `cell` where each block's own time puts it, just before the block goes to the caller.
    pub(crate) fn tell_timed(&mut self, cell: &'a Cell<Option<Timed>>) {
        self.timed_told = Some(cell);
    }

    /// Says when the next block starts, where its container gives it a time of its own.
    pub(crate) fn time(&mut self, time: Option<Time>) {
        self.time = time;
    }

    /// Says that times count from the stream's first presentation time, `pts`.
    pub(crate) fn times_from(&mut self, pts: Option<u64>) {
        self.first_pts = pts;
    }

    /// Says that the stream's first `samples` are dropped, whether or not this decode starts
    /// with them.
    pub(crate) fn delayed(&mut self, samples: u64) {
        self.delay = samples;
    }

    /// Where its own time puts the block about to be handed out, of `rate` Hz and without its first
    /// `dropped` samples.
    fn timed(&mut self, stated: Option<u64>, (rate, dropped): (u32, u64)) -> Option<Timed> {
        let time = self.time.take();
        if let (Some(pts), Some(first)) = (stated, self.first_pts) {
            let timed = Timed::by_pts(pts, first, rate);
            return Some(Timed {
                at: timed.at + dropped as f64,
                ..timed
            });
        }
        let time = time?;
        let delay = self.scaled(self.delay) as f64;
        Some(Timed {
            at: time.seconds * f64::from(rate) - delay + dropped as f64,
            within: time.within * f64::from(rate),
            frames_from: time.fixed.then_some(-delay),
        })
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
        self.count_block(whole);
        let position = self.position_of(whole, rate);
        self.position = Some(position.saturating_add(i64::try_from(whole).unwrap_or(i64::MAX)));
        let stated = self.stated.take();
        let tail = std::mem::take(&mut self.tail);
        let tail = self.scaled(tail);
        let cut = whole - tail.min(whole);
        let most = self.most.take().map(|m| self.scaled(m));
        let len = most.map_or(cut, |most| cut.min(most));
        let dropped = self.trim.skip.min(len);
        self.trim.skip -= dropped;
        let timed = self.timed(stated, (rate, dropped));
        if let Some(told) = self.timed_told {
            told.set(timed);
        }
        let left = self.trim.keep.map_or(u64::MAX, |k| k - self.samples.min(k));
        let taken = (len - dropped).min(left);
        if taken > 0 {
            if let Some(told) = self.told {
                told.set(position.saturating_add(dropped as i64));
            }
            if let Some(harm) = self.harm {
                harm.open.store(false, Ordering::Relaxed);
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
