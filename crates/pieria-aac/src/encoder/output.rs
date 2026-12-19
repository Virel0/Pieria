//! The bits each frame is given, and the frames as they go out. The decoder's buffer holds 6144
//! bits a channel; a frame takes the bit rate's share and whatever earlier frames left in the
//! buffer, up to all of it. A [`Planner`] gives each frame of a batch its target, in order, from
//! the buffer the batch starts with, how hard each frame is against the ones before, and how far
//! the buffer is from the level it is steered to; the
//! [`Output`] then counts what each frame really took and, for a constant bit rate, pads a frame
//! with a fill element where the buffer would overflow.

use pieria_core::Error;

use super::frame::Budget;
use super::settings::{Rate, Settings};
use super::writer::Writer;

/// How strongly a frame's bits follow its perceptual entropy against the average.
const FOLLOW: f32 = 0.3;

/// The share of the room for saved bits the buffer is steered to, and the share of the
/// difference each frame's target takes. Frames come in a little under their targets, and the
/// targets average a little under the bit rate's share (an average of ratios that follow the
/// entropy at a power below 1); without steering the buffer fills, and what it can't keep is
/// lost to an average rate or padded away at a constant one.
const LEVEL: f32 = 0.3;
const STEER: f32 = 0.1;

/// The fill element's type.
const FILL: u32 = 6;

/// Gives frames their bits in order.
#[derive(Debug)]
pub(crate) struct Planner {
    settings: Settings,
    /// The frames' average perceptual entropy so far.
    average: f32,
    /// The number of the next frame planned.
    index: u64,
    /// The number of the first frame planned.
    first: u64,
    /// The stream's last frame, once known: an average bit rate spends what the buffer saved
    /// over the frames left, rather than ending with it unspent.
    last: Option<u64>,
}

impl Planner {
    pub(crate) fn new(settings: Settings) -> Self {
        Self {
            settings,
            average: 0.0,
            index: 0,
            first: 0,
            last: None,
        }
    }

    /// Plans from frame `frame` on (`Encoder::numbered_from`).
    pub(crate) fn numbered_from(self, frame: u64) -> Self {
        Self {
            index: frame,
            first: frame,
            ..self
        }
    }

    /// Marks frame `frame` (counted from 0) as the stream's last.
    pub(crate) fn last(&mut self, frame: u64) {
        self.last = Some(frame);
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
                    self.average = if self.index == self.first {
                        e
                    } else {
                        0.9 * self.average + 0.1 * e
                    };
                    let ratio = if self.average > 0.0 {
                        (e / self.average).powf(FOLLOW).clamp(0.5, 2.0)
                    } else {
                        1.0
                    };
                    let level = (LEVEL * (most - own) as f32) as i64;
                    let steer = match (s.rate, self.last) {
                        // Near the end, the saved bits are shared out over the frames left.
                        (Rate::Average(_), Some(last)) if last >= self.index => {
                            saved / (last - self.index + 1) as i64
                        }
                        _ => ((saved - level) as f32 * STEER) as i64,
                    };
                    // Bits the buffer can't keep are spent rather than lost.
                    let least = (room - (most - own)).max(0);
                    let target =
                        ((own as f32 * ratio) as i64 + steer).clamp(least, room.max(least)) / 8 * 8;
                    saved += own - target;
                    Budget {
                        target: target as u32,
                        cap: room as u32,
                    }
                }
            };
            out.push(budget);
            self.index = self.index.saturating_add(1);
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
    /// At a constant bit rate, the bits short of a byte that a full buffer couldn't keep and a
    /// frame couldn't pad: they go out with the next frame's padding.
    spare: i64,
    /// The stream's last frame, once known: it pads the spare bits too where the buffer can give
    /// the rest of a byte, so the stream holds the bit rate to the byte.
    last: Option<u64>,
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
            spare: 0,
            last: None,
            adts,
            bytes: Vec::new(),
        }
    }

    /// Writes from frame `frame` on (`Encoder::numbered_from`).
    pub(crate) fn numbered_from(self, frame: u64) -> Self {
        Self {
            frames: frame,
            ..self
        }
    }

    /// The number of the next frame written: the frames written so far, after a start part way
    /// into a stream.
    pub(crate) fn frames(&self) -> u64 {
        self.frames
    }

    /// Bits saved in the decoder's buffer for the next frame.
    pub(crate) fn saved(&self) -> i64 {
        self.saved
    }

    /// Marks frame `frame` (counted from 0) as the stream's last.
    pub(crate) fn last(&mut self, frame: u64) {
        self.last = Some(frame);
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
        let constant = matches!(s.rate, Rate::Constant(_));
        let total = self.saved + own + self.spare;
        let over = total - 8 * unpadded - keep;
        if constant && over > 0 {
            let mut up = w.clone();
            fill(&mut up, (unpadded + (over + 7) / 8) as usize);
            if self.last == Some(self.frames) && total >= 8 * bytes(up.len()) {
                w = up;
            } else if over >= 8 {
                fill(&mut w, (unpadded + over / 8) as usize);
            }
        }
        let left = total - 8 * bytes(w.len());
        self.saved = left.min(keep);
        self.spare = if constant { (left - keep).max(0) } else { 0 };
        w.put(END, END_BITS as u32);
        let raw = w.finish();
        self.bytes.clear();
        if self.adts {
            self.bytes.extend_from_slice(&s.adts_header(7 + raw.len()));
        }
        self.bytes.extend_from_slice(&raw);
        self.frames = self.frames.saturating_add(1);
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
