//! A transport stream's audio put where its packets say it's shown.
//!
//! Everything after this counts samples, from the stream's first presentation time. Where packets
//! were lost or a recording was joined, the count falls behind the times the later packets
//! state, or runs ahead of them, and the sound would stay out of step with the pictures to the
//! end. So a gap is filled with silence, and samples that would be shown before those already
//! handed on are dropped. A difference of up to [`TOLERANCE_MS`] is left alone: packets state
//! times rounded to a tick or a millisecond, and no sound is cut for that.
//!
//! A run from a later segment decodes from the stream's start, so it gets the same samples in
//! the same places as the full run.

use std::ops::ControlFlow;

use pieria_audio::Audio;
use pieria_core::audio::{Block, FloatBlock};

use super::{Kept, shape};
use crate::Failure;

/// How far a stated time may be from where the samples so far end, in milliseconds, before the
/// audio is moved: under the 10.7 ms a DTS frame of 512 samples lasts at 48 kHz, so that one lost
/// frame of the usual codecs shows.
pub(super) const TOLERANCE_MS: i64 = 10;

/// A transport stream's clock, in ticks a second, and the ticks it wraps at.
const CLOCK: i64 = 90_000;
const WRAP: u64 = 1 << 33;

/// The most samples of silence, a channel, handed on at a time.
const SILENCE: usize = 4096;

/// Where the samples of a stream stand, in samples from its first stated time.
#[derive(Default)]
pub(super) struct Timeline {
    /// The first time stated, in ticks; none where the container states none.
    zero: Option<u64>,
    /// Where the next block goes unless a time says otherwise.
    next: i64,
    /// The samples handed on.
    out: i64,
    kept: Kept,
    ints: Vec<i32>,
    floats: Vec<f32>,
}

impl Timeline {
    /// Hands `audio`, shown at `stated` where its packet says, on to `each`: after silence where
    /// it starts later than the samples before it end, without the samples they already cover.
    pub(super) fn place(
        &mut self,
        audio: &Audio<'_>,
        stated: Option<u64>,
        each: &mut dyn FnMut(&Audio<'_>) -> Result<ControlFlow<()>, Failure>,
    ) -> Result<ControlFlow<()>, Failure> {
        let (_, rate) = shape(audio);
        let rate = i64::from(rate);
        if let Some(pts) = stated {
            let zero = *self.zero.get_or_insert(pts);
            let at = (after(zero, pts) * rate + CLOCK / 2).div_euclid(CLOCK);
            if (at - self.next).abs() * 1000 > TOLERANCE_MS * rate {
                self.next = at;
            }
        }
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

/// The ticks from `zero` to `pts`, the shorter way round the clock.
fn after(zero: u64, pts: u64) -> i64 {
    let ahead = pts.wrapping_sub(zero) % WRAP;
    // Below 2^33.
    let ahead = ahead as i64;
    if ahead < (WRAP / 2) as i64 {
        ahead
    } else {
        ahead - WRAP as i64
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
