//! Audio put where its container says it's shown.
//!
//! Everything after this counts samples, from the stream's first one. Where frames were lost, or a
//! recording was joined, the count falls behind the times the later frames have in the file, or
//! runs ahead of them, and the sound would stay out of step with the pictures to the end. So a
//! gap is filled with silence, and samples that would be shown before those already handed on are
//! dropped. A difference of up to [`TOLERANCE_MS`] is left alone: containers round their times to
//! a tick or a millisecond, and no sound is cut for that.
//!
//! One time may be wrong. A move of more than [`DOUBT_MS`] waits for the next time to bear it out,
//! the sound between held back; silence is never made past the video's end; and sound whose times
//! fall well behind what was handed on, twice in a row, is refused.
//!
//! A run from a later segment gives the same samples in the same places as the full run. It
//! decodes from the stream's start, or from near its segment where the frames' places can be told
//! from their times there ([`Timeline::find`], [`grid`]).

use std::ops::ControlFlow;

use pieria_audio::{Audio, Timed};
use pieria_core::audio::{Block, FloatBlock};

use super::{Kept, shape};
use crate::Failure;

mod grid;
mod held;

use grid::Grid;
use held::Held;

/// How far a stated time may be from where the samples so far end, in milliseconds, before the
/// audio is moved: under the 10.7 ms a DTS frame of 512 samples lasts at 48 kHz, so that one lost
/// frame of the usual codecs shows.
pub(super) const TOLERANCE_MS: i64 = 10;

/// The furthest one time alone moves the sound, in milliseconds.
const DOUBT_MS: i64 = 500;

/// How far behind the sound handed on two times in a row have to be to be refused, in
/// milliseconds: as far as the video's times may fall (`pieria_remux::transport_rises`).
const BACK_MS: i64 = 2000;

/// The most sound held back for the next time, in milliseconds: MPEG-TS states one at least every
/// 700 ms (H.222.0, 2.7.4).
const HELD_MS: i64 = 1000;

/// The most samples of silence, a channel, handed on at a time.
const SILENCE: usize = 4096;

/// What takes the sound once it's placed.
type Each<'a> = dyn FnMut(&Audio<'_>) -> Result<ControlFlow<()>, Failure> + 'a;

/// Where the samples of a stream stand, in samples from its first.
#[derive(Default)]
pub(super) struct Timeline {
    /// Where the video ends, in nanoseconds from the stream's first sample, where that's known.
    end_ns: Option<i64>,
    /// Where the next block goes unless a time says otherwise.
    next: i64,
    /// Where the samples handed on end.
    out: i64,
    grid: Grid,
    doubt: Option<Doubt>,
    kept: Kept,
    ints: Vec<i32>,
    floats: Vec<f32>,
}

/// A time so far off that the next has to bear it out.
struct Doubt {
    /// How far it would move the sound, in samples.
    shift: i64,
    /// The blocks held back since, and how many samples they are; no more are once it's given up.
    held: Option<Vec<Held>>,
    samples: i64,
}

/// Where a decode from midway starts ([`Timeline::find`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Found {
    /// The block is the full run's from this sample on.
    At(i64),
    NotYet,
    /// The times don't say: the stream has to be decoded from its start.
    Never,
}

impl Timeline {
    /// A timeline beside video that ends `end_ns` after the stream's first sample.
    pub(super) fn until(end_ns: Option<i64>) -> Self {
        Self {
            end_ns,
            ..Self::default()
        }
    }

    /// Hands `audio`, shown at `timed` where its container says, on to `each`: after silence where
    /// it starts later than the samples before it end, without the samples they already cover.
    pub(super) fn place(
        &mut self,
        audio: &Audio<'_>,
        timed: Option<Timed>,
        each: &mut Each<'_>,
    ) -> Result<ControlFlow<()>, Failure> {
        let (_, rate) = shape(audio);
        let len = i64::try_from(audio.len()).unwrap_or(i64::MAX);
        let on_grid = self.grid.look(len, rate, timed);
        let rate = i64::from(rate);
        if let Some(timed) = timed
            && self.follow(timed, on_grid, (rate, each))?.is_break()
        {
            return Ok(ControlFlow::Break(()));
        }
        if let Some(doubt) = &mut self.doubt
            && let Some(held) = &mut doubt.held
        {
            held.push(Held::of(audio));
            doubt.samples += len;
            if doubt.samples * 1000 > HELD_MS * rate {
                return self.let_go(each);
            }
            return Ok(ControlFlow::Continue(()));
        }
        self.hand_on(audio, each)
    }

    /// Hands on what's still held back, at the stream's end: no time bore the last one out.
    pub(super) fn finish(&mut self, each: &mut Each<'_>) -> Result<ControlFlow<()>, Failure> {
        self.let_go(each)
    }

    /// Looks at a block of a decode started midway for where the full run has it, by its time and
    /// those before it. Once found, the block is to go to [`Timeline::hand_on`] and the next ones to
    /// [`Timeline::place`].
    pub(super) fn find(&mut self, audio: &Audio<'_>, timed: Option<Timed>) -> Found {
        let (_, rate) = shape(audio);
        let len = i64::try_from(audio.len()).unwrap_or(i64::MAX);
        match self.grid.look(len, rate, timed) {
            Some(at) => {
                (self.next, self.out) = (at, at);
                Found::At(at)
            }
            None if self.grid.none() => Found::Never,
            None => Found::NotYet,
        }
    }

    /// Moves the sound to where `timed` puts the block about to come, `on_grid` being its place
    /// among the stream's frames if that's sure; or holds it back until the next time, or lets
    /// what was held go.
    fn follow(
        &mut self,
        timed: Timed,
        on_grid: Option<i64>,
        (rate, each): (i64, &mut Each<'_>),
    ) -> Result<ControlFlow<()>, Failure> {
        let held = self.doubt.as_ref().map_or(0, |d| d.samples);
        let counted = self.next + held;
        let off = timed.at - counted as f64;
        let shift = timed.at.round() as i64 - counted;
        if shift.saturating_abs().saturating_mul(1000) <= TOLERANCE_MS * rate {
            let flow = self.forget(each)?;
            // Where the sound stands on no frame's start but within the time's rounding, as in a file
            // whose frames don't all last the same, it's left there.
            let stands = off.abs() <= timed.within + 0.5 && !self.grid.starts(self.next);
            if let Some(at) = on_grid.filter(|_| !stands) {
                self.next = at;
            }
            return Ok(flow);
        }
        let at = self.grid.snap(timed);
        let end = self
            .end_ns
            .map(|ns| i128::from(ns) * i128::from(rate) / 1_000_000_000);
        if shift > 0 && end.is_some_and(|end| i128::from(at) > end) {
            return self.forget(each);
        }
        let shift = at.saturating_sub(counted);
        let within = |d: i64, ms: i64| d.saturating_abs().saturating_mul(1000) <= ms * rate;
        let borne_out = self.doubt.as_ref().map(|d| d.shift);
        if let Some(first) = borne_out.filter(|&d| within(d.saturating_sub(shift), DOUBT_MS)) {
            let back = BACK_MS * rate / 1000;
            if (self.next + first).max(at) < self.out - back {
                return Err(Failure::new(4, "audio whose times jump back"));
            }
            self.next += first;
            let flow = self.forget(each)?;
            // This time's own word, where it moves the sound on.
            if !within(at - self.next, TOLERANCE_MS) {
                self.next = at;
            }
            return Ok(flow);
        }
        let flow = self.forget(each)?;
        if within(shift, DOUBT_MS) {
            self.next = at;
        } else {
            self.doubt = Some(Doubt {
                shift,
                held: Some(Vec::new()),
                samples: 0,
            });
        }
        Ok(flow)
    }

    /// Lets go of what's held back and of the time in doubt.
    fn forget(&mut self, each: &mut Each<'_>) -> Result<ControlFlow<()>, Failure> {
        let flow = self.let_go(each);
        self.doubt = None;
        flow
    }

    /// Hands on what's held back, where the sound now stands.
    fn let_go(&mut self, each: &mut Each<'_>) -> Result<ControlFlow<()>, Failure> {
        let held = self.doubt.as_mut().and_then(|d| {
            d.samples = 0;
            d.held.take()
        });
        for block in held.into_iter().flatten() {
            if self.hand_on(&block.audio(), each)?.is_break() {
                return Ok(ControlFlow::Break(()));
            }
        }
        Ok(ControlFlow::Continue(()))
    }

    /// Hands `audio` on where the sound stands: the silence before it, and what of it isn't covered.
    pub(super) fn hand_on(
        &mut self,
        audio: &Audio<'_>,
        each: &mut Each<'_>,
    ) -> Result<ControlFlow<()>, Failure> {
        while self.next > self.out {
            let most = SILENCE as i64;
            let len = (self.next - self.out).min(most);
            // At most `SILENCE`.
            let silence = silent(audio, len as usize, (&mut self.ints, &mut self.floats));
            self.out += len;
            if each(&silence)?.is_break() {
                return Ok(ControlFlow::Break(()));
            }
        }
        let len = i64::try_from(audio.len()).unwrap_or(i64::MAX);
        let covered = (self.out - self.next).min(len);
        self.next += len;
        if covered == len {
            return Ok(ControlFlow::Continue(()));
        }
        self.out += len - covered;
        each(
            &self
                .kept
                .after(*audio, usize::try_from(covered).unwrap_or(0)),
        )
    }
}

/// `len` samples a channel of silence in `audio`'s form.
fn silent<'a>(
    audio: &Audio<'_>,
    len: usize,
    (ints, floats): (&'a mut Vec<i32>, &'a mut Vec<f32>),
) -> Audio<'a> {
    match audio {
        Audio::Int(b) => {
            ints.resize(len * usize::from(b.channels), 0);
            Audio::Int(Block {
                len,
                samples: ints,
                sample_rate: b.sample_rate,
                bits_per_sample: b.bits_per_sample,
                channels: b.channels,
            })
        }
        Audio::Float(b) => {
            floats.resize(len * usize::from(b.channels), 0.0);
            Audio::Float(FloatBlock {
                len,
                samples: floats,
                sample_rate: b.sample_rate,
                channels: b.channels,
            })
        }
    }
}

#[cfg(test)]
mod tests;
