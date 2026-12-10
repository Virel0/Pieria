//! The bits each frame is given, and the frames as they go out. The decoder's buffer holds 6144
//! bits a channel; a frame takes the bit rate's share and whatever earlier frames left in the
//! buffer, up to all of it. A [`Planner`] gives each frame of a batch its target, in order, from
//! the buffer the batch starts with and how hard each frame is against the ones before; the
//! [`Output`] then counts what each frame really took and, for a constant bit rate, pads a frame
//! with a fill element where the buffer would overflow.

use pieria_core::Error;

use super::frame::Budget;
use super::settings::{Rate, Settings};
use super::writer::Writer;

/// How strongly a frame's bits follow its perceptual entropy against the average.
const FOLLOW: f32 = 0.5;

/// The fill element's type.
const FILL: u32 = 6;

/// Gives frames their bits in order.
#[derive(Debug)]
pub(crate) struct Planner {
    settings: Settings,
    /// The frames' average perceptual entropy so far.
    average: f32,
    /// Frames planned.
    index: u64,
}

impl Planner {
    pub(crate) fn new(settings: Settings) -> Self {
        Self {
            settings,
            average: 0.0,
            index: 0,
        }
    }

    /// The budgets of the next frames, of perceptual entropy `entropy` each, the first with
    /// `saved` bits in the buffer. Each later frame is planned as if the one before took its
    /// target, so whatever a frame leaves unused only adds to the buffer.
    pub(crate) fn plan(&mut self, entropy: &[f32], saved: i64) -> Vec<Budget> {
        let s = self.settings;
        let most = i64::from(s.most_bits());
        let mut saved = saved;
        let mut out = Vec::with_capacity(entropy.len());
        for &e in entropy {
            let own = i64::from(s.frame_bits(self.index));
            // A frame that took more than it was given leaves a debt the next ones pay back.
            // Frames are written in whole bytes, so they are planned in whole bytes: a frame
            // that fits its target then never takes the buffer below empty.
            let room = (own + saved).clamp(0, most) / 8 * 8;
            let budget = match s.rate {
                Rate::Quality(_) => Budget {
                    target: most as u32,
                    cap: most as u32,
                },
                Rate::Constant(_) | Rate::Average(_) => {
                    self.average = if self.index == 0 {
                        e
                    } else {
                        0.9 * self.average + 0.1 * e
                    };
                    let ratio = if self.average > 0.0 {
                        (e / self.average).powf(FOLLOW).clamp(0.5, 2.0)
                    } else {
                        1.0
                    };
                    // Bits the buffer can't keep are spent rather than lost.
                    let least = (room - (most - own)).max(0);
                    let target =
                        ((own as f32 * ratio) as i64).clamp(least, room.max(least)) / 8 * 8;
                    saved += own - target;
                    Budget {
                        target: target as u32,
                        cap: room as u32,
                    }
                }
            };
            out.push(budget);
            self.index += 1;
        }
        out
    }
}

/// Counts the frames as they go out, and pads them where a constant bit rate needs it.
#[derive(Debug)]
pub(crate) struct Output {
    settings: Settings,
    /// Frames written.
    frames: u64,
    /// Bits saved in the decoder's buffer.
    saved: i64,
    /// Whether frames get ADTS headers.
    adts: bool,
    bytes: Vec<u8>,
}

impl Output {
    pub(crate) fn new(settings: Settings, adts: bool) -> Self {
        Self {
            settings,
            frames: 0,
            saved: 0,
            adts,
            bytes: Vec::new(),
        }
    }

    /// Frames written so far.
    pub(crate) fn frames(&self) -> u64 {
        self.frames
    }

    /// Bits saved in the decoder's buffer for the next frame.
    pub(crate) fn saved(&self) -> i64 {
        self.saved
    }

    /// Ends the raw data block `w` holds (its elements) with the end element, padded first with
    /// fill elements where a constant bit rate needs it, and hands it out with its ADTS header if
    /// the stream has them.
    pub(crate) fn write(
        &mut self,
        mut w: Writer,
        each: &mut impl FnMut(&[u8]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let s = self.settings;
        let own = i64::from(s.frame_bits(self.frames));
        let keep = i64::from(s.most_bits()) - own;
        let bytes = |bits: usize| (bits + END_BITS).div_ceil(8) as i64;
        let unpadded = bytes(w.len());
        let over = self.saved + own - 8 * unpadded - keep;
        if matches!(s.rate, Rate::Constant(_)) && over >= 8 {
            fill(&mut w, (unpadded + over / 8) as usize);
        }
        let used = 8 * bytes(w.len());
        self.saved = (self.saved + own - used).min(keep);
        w.put(END, END_BITS as u32);
        let raw = w.finish();
        self.bytes.clear();
        if self.adts {
            self.bytes.extend_from_slice(&s.adts_header(7 + raw.len()));
        }
        self.bytes.extend_from_slice(&raw);
        self.frames += 1;
        each(&self.bytes)
    }
}

/// Bits of the end element, and its type.
const END_BITS: usize = 3;
const END: u32 = 7;

/// Adds fill elements of zero bytes to `w` so that with the end element it makes `bytes` bytes,
/// as AudioToolbox pads its frames at a constant bit rate (`docs/observations/aac-encoding.md`),
/// or the fewest past them it can. A fill element of c bytes takes 7 bits and the bytes, or
/// from 14 bytes 15 bits and the bytes, and holds at most 269: one element can end anywhere in a
/// byte's eight bits, as its size takes 7 bits more than whole bytes.
fn fill(w: &mut Writer, bytes: usize) {
    let mut goal = 8 * bytes;
    while goal < w.len() + END_BITS + SHORT_FILL {
        goal += 8;
    }
    loop {
        // The bits the fill elements may still take, so that the end element ends in the last byte.
        let room = goal - END_BITS - w.len();
        if room < SHORT_FILL {
            return;
        }
        let short = (room - SHORT_FILL) / 8;
        let count = if short < 14 {
            short
        } else {
            ((room - LONG_FILL) / 8).min(269)
        };
        w.put(FILL, 3);
        if count >= 14 {
            w.put(15, 4);
            w.put((count - 14) as u32, 8);
        } else {
            w.put(count as u32, 4);
        }
        for _ in 0..count {
            w.put(0, 8);
        }
    }
}

/// The bits of a fill element's header: its type and count, and the count's extra byte.
const SHORT_FILL: usize = 7;
const LONG_FILL: usize = 15;

#[cfg(test)]
mod tests;
