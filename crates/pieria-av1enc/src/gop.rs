//! A group of pictures: a key frame, then inter frames each predicting from the frame before,
//! with a key frame again every so many frames, at a constant quantizer or sized to a target
//! bit rate.

use pieria_core::{Error, Limits};

use crate::encoder::{Encoded, Encoder, Picture, Settings};
use crate::rate::{Controller, Rate};
use crate::tools::Tools;

/// Encodes a sequence of pictures: a key frame every `key_interval` frames, the first
/// included, and inter frames between, each predicting from the reconstruction of the frame
/// before.
#[derive(Debug, Clone)]
pub struct Gop {
    encoder: Encoder,
    key_interval: u32,
    /// Frames coded since the last key frame, that one included.
    since_key: u32,
    /// The reconstruction of the frame before, while the next frame is an inter frame: one
    /// allocation per plane, none larger than the luma plane [`Encoder::new`] checks against
    /// [`Limits`]' `max_allocation`.
    reference: Option<[Vec<u16>; 3]>,
    /// The target bit rate's state; none at constant quality.
    rate: Option<Controller>,
}

impl Gop {
    /// A sequence of frames of `settings`, a key frame every `key_interval` frames (1 for key
    /// frames only); refused as [`Encoder::new`] refuses, or for an interval of 0.
    pub fn new(settings: Settings, key_interval: u32, limits: &Limits) -> Result<Self, Error> {
        if key_interval == 0 {
            return Err(Error::Invalid {
                at: 0,
                what: "AV1 encoder key frame interval",
            });
        }
        Ok(Self {
            encoder: Encoder::new(settings, limits)?,
            key_interval,
            since_key: 0,
            reference: None,
            rate: None,
        })
    }

    /// The sequence with its quantizers picked by `rate` (at first, every frame takes the
    /// settings' quantizer); refused for a target of 0 bits or a frame rate of 0.
    pub fn with_rate(mut self, rate: Rate) -> Result<Self, Error> {
        let s = self.encoder.settings();
        let samples = u64::from(s.width) * u64::from(s.height);
        self.rate = Controller::new(rate, samples, s.bit_depth, s.quantizer)?;
        Ok(self)
    }

    /// The sequence with the in-loop filters of `tools` on and the rest off (none are, at
    /// first).
    pub fn with_tools(mut self, tools: Tools) -> Self {
        self.encoder = self.encoder.with_tools(tools);
        self
    }

    /// The encoder, for its sequence header and configuration record.
    pub fn encoder(&self) -> &Encoder {
        &self.encoder
    }

    /// Encodes the next picture: a key frame at the start of each interval, else an inter
    /// frame. A picture that fails to code changes nothing, so the next one takes its place.
    pub fn encode(&mut self, picture: &Picture<'_>) -> Result<Encoded, Error> {
        let reference = self
            .reference
            .as_ref()
            .filter(|_| self.since_key < self.key_interval);
        let inter = reference.is_some();
        let coded = match self.rate.as_mut() {
            Some(rate) => sized(&self.encoder, rate, picture, reference, self.key_interval)?,
            None => match reference {
                Some(reference) => self.encoder.encode_inter(picture, reference)?,
                None => self.encoder.encode(picture)?,
            },
        };
        self.since_key = if inter { self.since_key + 1 } else { 1 };
        // The reconstruction is kept only while the next frame predicts from it, so key
        // frames alone (an interval of 1) hold no copy.
        self.reference = (self.since_key < self.key_interval).then(|| coded.reconstruction.clone());
        Ok(coded)
    }
}

/// Codes `picture`, a key frame without `reference`, at the quantizer `rate` picks, and
/// counts its bits; a key frame that misses its target by more than half or twice is coded
/// once more at the quantizer the model then gives. The rate's state changes only once the
/// frame is coded.
fn sized(
    encoder: &Encoder,
    rate: &mut Controller,
    picture: &Picture<'_>,
    reference: Option<&[Vec<u16>; 3]>,
    interval: u32,
) -> Result<Encoded, Error> {
    let key = reference.is_none();
    let mut state = rate.clone();
    let mut coded = encoder.encode_at(picture, reference, state.quantizer(key, interval))?;
    let bits = |c: &Encoded| c.data.len() as f64 * 8.0;
    state.learn(key, coded.quantizer, bits(&coded));
    let target = state.target(key, interval);
    if key && (bits(&coded) < target / 2.0 || bits(&coded) > target * 2.0) {
        let q = state.quantizer(key, interval);
        if q != coded.quantizer {
            coded = encoder.encode_at(picture, None, q)?;
            state.learn(key, coded.quantizer, bits(&coded));
        }
    }
    state.spend(key, interval, coded.quantizer, bits(&coded));
    *rate = state;
    Ok(coded)
}

#[cfg(test)]
mod tests;
