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
/// The most an inter frame's quantizer index moves from the frame before.
pub(crate) const MAX_STEP: u8 = 24;
/// How much of a new measurement replaces the model's old one.
const LEARN: f64 = 0.5;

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
        }))
    }

    /// The bits a frame should take: a key frame's share if `key`, else an inter frame's, in
    /// sequences of a key frame every `interval` frames.
    pub(crate) fn share(&self, key: bool, interval: u32) -> f64 {
        let n = f64::from(interval.max(1));
        let key_share = KEY_SHARE.min(n);
        let unit = self.per_frame * n / (key_share + n - 1.0);
        if key { unit * key_share } else { unit }
    }

    /// The bits the next frame aims for.
    pub(crate) fn target(&self, key: bool, interval: u32) -> f64 {
        let share = self.share(key, interval);
        (share - self.buffer / HORIZON).clamp(share / 4.0, share * 2.0)
    }

    /// The quantizer for the next frame, a key frame if `key`.
    pub(crate) fn quantizer(&self, key: bool, interval: u32) -> u8 {
        let kind = usize::from(!key);
        let hardness = self.hardness.get(kind).copied().flatten().or_else(|| {
            // Before the first inter frame, guess from the key frames.
            self.hardness
                .first()
                .copied()
                .flatten()
                .map(|h| h / KEY_SHARE)
        });
        let Some(hardness) = hardness else {
            return self.last;
        };
        let step = hardness * self.samples / self.target(key, interval);
        let q = (1..=u8::MAX)
            .find(|&q| f64::from(ac_q(self.bit_depth, q)) >= step)
            .unwrap_or(u8::MAX);
        if key {
            q
        } else {
            q.clamp(
                self.last.saturating_sub(MAX_STEP),
                self.last.saturating_add(MAX_STEP),
            )
        }
    }

    /// Learns from a frame, a key frame if `key`, coded at `quantizer` in `bits`.
    pub(crate) fn learn(&mut self, key: bool, quantizer: u8, bits: f64) {
        let measured = bits * f64::from(ac_q(self.bit_depth, quantizer)) / self.samples;
        if let Some(slot) = self.hardness.get_mut(usize::from(!key)) {
            *slot = Some(slot.map_or(measured, |h| h + LEARN * (measured - h)));
        }
    }

    /// Counts a frame, a key frame if `key`, coded at `quantizer` in `bits`, against its
    /// share.
    pub(crate) fn spend(&mut self, key: bool, interval: u32, quantizer: u8, bits: f64) {
        self.buffer += bits - self.share(key, interval);
        self.last = quantizer;
    }
}

#[cfg(test)]
mod tests;
