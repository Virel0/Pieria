//! Rate control: which quantizer each frame of a [`crate::Gop`] is coded at.
//!
//! At constant quality every frame takes the settings' quantizer. With a target bit rate, each
//! frame has a share of the bits: a key frame [`KEY_SHARE`] times an inter frame's (no more
//! than its interval holds), the shares of a key frame interval adding up to the interval's
//! bits. A buffer counts the bits spent past the shares so far, and each frame's target is its
//! share less the buffer spread over the next [`HORIZON`] frames, held between a quarter of
//! the share and twice it. The quantizer is the one a model of the bits predicts for the
//! target: a frame's bits fall as one over the AC quantizer step, scaled by a measure of how
//! hard frames of that kind are, which each coded frame updates. An inter frame's quantizer
//! moves at most [`MAX_STEP`] from the frame before; a key frame that takes under half or
//! over twice its target is coded once more at the quantizer the updated model gives.

use pieria_core::Error;

use crate::tables::ac_q;

/// How many inter frames' bits a key frame's share is worth.
pub(crate) const KEY_SHARE: f64 = 4.0;
/// Over how many frames the buffer's surplus or shortfall is paid back.
pub(crate) const HORIZON: f64 = 8.0;
/// [`KEY_SHARE`] and [`HORIZON`] for [`crate::Preset::LIVE`]: with the buffer paid back
/// over more frames the quantizer moves less from one to the next, and with both the same
/// bytes scored higher on film (`docs/decisions/av1-encoder.md`).
const LIVE_PACE: (f64, f64) = (3.0, 48.0);
/// The most an inter frame's quantizer index moves from the frame before.
pub(crate) const MAX_STEP: u8 = 24;
/// How much of a new measurement replaces the model's old one.
const LEARN: f64 = 0.5;
/// The power of the step a key frame's bits are taken to fall as when a steep controller
/// codes it again finer: frames with noise grow much faster than one over the step, and a
/// key frame far past its target starves the frames after it.
const KEY_SLOPE: f64 = 2.0;
/// The steepest a steep controller takes inter frames' bits to fall with the step.
const MAX_SLOPE: f64 = 8.0;
/// The least the step moves from one inter frame to the next, as a share of itself, for
/// the two frames' bits to say how they fall with it: nearer, and the frames' own
/// differences outweigh the step's.
const MOVED: f64 = 0.05;

/// The first quantizer whose AC step at `bit_depth` is `factor` times that of `quantizer`
/// or more.
pub(crate) fn scaled(bit_depth: u8, quantizer: u8, factor: f64) -> u8 {
    let step = f64::from(ac_q(bit_depth, quantizer)) * factor;
    (1..=u8::MAX)
        .find(|&q| f64::from(ac_q(bit_depth, q)) >= step)
        .unwrap_or(u8::MAX)
}

/// How a sequence picks each frame's quantizer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rate {
    /// Every frame at the settings' quantizer.
    ConstantQuality,
    /// Frames sized to average `bits_per_second` at `frame_rate` frames per second, given as a
    /// fraction (numerator, denominator); the settings' quantizer is where the first frame
    /// starts.
    TargetBitrate {
        /// The bits a second of frames should take, on average.
        bits_per_second: u64,
        /// Frames per second, as numerator and denominator.
        frame_rate: (u32, u32),
    },
}

/// The state of a target bit rate.
#[derive(Debug, Clone)]
pub(crate) struct Controller {
    /// Bits per frame on average.
    per_frame: f64,
    /// Bits spent past the frames' shares so far.
    buffer: f64,
    /// Bits × AC step per sample of key and inter frames, once one has been coded.
    hardness: [Option<f64>; 2],
    /// The quantizer of the frame before.
    last: u8,
    /// Samples in a luma plane.
    samples: f64,
    bit_depth: u8,
    /// How many inter frames' bits a key frame's share is worth, and over how many frames
    /// the buffer is paid back.
    pace: (f64, f64),
    /// Whether the controller is steep ([`Controller::steep`]).
    steep: bool,
    /// The power of the step that inter frames' bits were last seen to fall as, 1 or more.
    slope: f64,
    /// The AC step and the bits of the inter frame before, if the frame before was one.
    before: Option<(f64, f64)>,
}

impl Controller {
    /// A controller for `rate`'s target over frames of `samples` luma samples at `bit_depth`,
    /// starting at `quantizer`; none at constant quality, an error for a target of 0 bits or
    /// a frame rate of 0.
    pub(crate) fn new(
        rate: Rate,
        samples: u64,
        bit_depth: u8,
        quantizer: u8,
    ) -> Result<Option<Self>, Error> {
        let Rate::TargetBitrate {
            bits_per_second,
            frame_rate: (num, den),
        } = rate
        else {
            return Ok(None);
        };
        if bits_per_second == 0 || num == 0 || den == 0 {
            return Err(Error::Invalid {
                at: 0,
                what: "AV1 encoder target bit rate",
            });
        }
        Ok(Some(Self {
            per_frame: bits_per_second as f64 * f64::from(den) / f64::from(num),
            buffer: 0.0,
            hardness: [None; 2],
            last: quantizer,
            samples: samples as f64,
            bit_depth,
            pace: (KEY_SHARE, HORIZON),
            steep: false,
            slope: 1.0,
            before: None,
        }))
    }

    /// Makes the controller steep, or not: a steep one doesn't take a frame's bits to fall
    /// as one over the step where frames show otherwise. It measures the power they fall
    /// as from one inter frame to the next and moves the quantizer by that much less, and
    /// codes a key frame again finer as if its bits fell as the step to [`KEY_SLOPE`].
    pub(crate) fn steep(&mut self, steep: bool) {
        self.steep = steep;
    }

    /// Paces the controller as [`crate::Preset::LIVE`]'s if `live`, else as the others'.
    pub(crate) fn pace(&mut self, live: bool) {
        self.pace = if live {
            LIVE_PACE
        } else {
            (KEY_SHARE, HORIZON)
        };
    }

    /// The bits a frame should take: a key frame's share if `key`, else an inter frame's, in
    /// sequences of a key frame every `interval` frames.
    pub(crate) fn share(&self, key: bool, interval: u32) -> f64 {
        let n = f64::from(interval.max(1));
        let key_share = self.pace.0.min(n);
        let unit = self.per_frame * n / (key_share + n - 1.0);
        if key { unit * key_share } else { unit }
    }

    /// The bits the next frame aims for.
    pub(crate) fn target(&self, key: bool, interval: u32) -> f64 {
        let share = self.share(key, interval);
        (share - self.buffer / self.pace.1).clamp(share / 4.0, share * 2.0)
    }

    /// The quantizer for the next frame, a key frame if `key`.
    pub(crate) fn quantizer(&self, key: bool, interval: u32) -> u8 {
        let kind = usize::from(!key);
        let hardness = self.hardness.get(kind).copied().flatten().or_else(|| {
            // Before the first inter frame, guess from the key frames: a quarter of their
            // bits, or for a steep controller half, as frames with noise predict badly.
            let share = if self.steep {
                KEY_SHARE / 2.0
            } else {
                KEY_SHARE
            };
            self.hardness.first().copied().flatten().map(|h| h / share)
        });
        let Some(hardness) = hardness else {
            return self.last;
        };
        let mut step = hardness * self.samples / self.target(key, interval);
        if self.steep && !key {
            // From the step before, as far as bits falling as its power `slope` ask.
            let last = f64::from(ac_q(self.bit_depth, self.last));
            step = last * (step / last).powf(1.0 / self.slope);
        }
        let q = self.at_step(step);
        if key {
            q
        } else {
            q.clamp(
                self.last.saturating_sub(MAX_STEP),
                self.last.saturating_add(MAX_STEP),
            )
        }
    }

    /// The first quantizer whose AC step is `step` or more.
    fn at_step(&self, step: f64) -> u8 {
        (1..=u8::MAX)
            .find(|&q| f64::from(ac_q(self.bit_depth, q)) >= step)
            .unwrap_or(u8::MAX)
    }

    /// The quantizer to code a key frame at again, after it took `bits` at `quantizer` and
    /// was learnt from: the model's, or for a steep controller that wants the frame finer,
    /// the coarser of the model's and the one bits falling as the step to [`KEY_SLOPE`]
    /// give. A frame under its target is never sent coarser than it was, so that needs no
    /// limit of its own.
    pub(crate) fn key_again(&self, interval: u32, quantizer: u8, bits: f64) -> u8 {
        let model = self.quantizer(true, interval);
        if !self.steep || model >= quantizer || bits <= 0.0 {
            return model;
        }
        let step = f64::from(ac_q(self.bit_depth, quantizer));
        let wanted = (bits / self.target(true, interval)).powf(1.0 / KEY_SLOPE);
        model.max(self.at_step(step * wanted))
    }

    /// Learns from a frame, a key frame if `key`, coded at `quantizer` in `bits`.
    pub(crate) fn learn(&mut self, key: bool, quantizer: u8, bits: f64) {
        let step = f64::from(ac_q(self.bit_depth, quantizer));
        if let (false, Some((before, took))) = (key, self.before) {
            // The power of the step the bits fell as since the frame before, if the step
            // moved: held to 1 or more, as a step is never moved further than the model's.
            let moved = (before / step).ln();
            let fell = (bits / took).ln() / moved;
            if moved.abs() >= MOVED && fell.is_finite() {
                self.slope += LEARN * (fell.clamp(1.0, MAX_SLOPE) - self.slope);
            }
        }
        self.before = (!key && bits > 0.0).then_some((step, bits));
        let measured = bits * f64::from(ac_q(self.bit_depth, quantizer)) / self.samples;
        if let Some(slot) = self.hardness.get_mut(usize::from(!key)) {
            *slot = Some(slot.map_or(measured, |h| h + LEARN * (measured - h)));
        }
    }

    /// Counts `bits` more than frames were counted with, or fewer if negative, where they
    /// were counted before all were coded.
    pub(crate) fn owe(&mut self, bits: f64) {
        self.buffer += bits;
    }

    /// Counts a frame, a key frame if `key`, coded at `quantizer` in `bits`, against its
    /// share.
    pub(crate) fn spend(&mut self, key: bool, interval: u32, quantizer: u8, bits: f64) {
        self.buffer += bits - self.share(key, interval);
        self.last = quantizer;
    }
}

#[cfg(test)]
mod steep;
#[cfg(test)]
mod tests;
