//! A group of pictures: a key frame, then inter frames each predicting from the frame before,
//! with a key frame again every so many frames.

use pieria_core::{Error, Limits};

use crate::encoder::{Encoded, Encoder, Picture, Settings};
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
        })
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
        let coded = match reference {
            Some(reference) => self.encoder.encode_inter(picture, reference)?,
            None => self.encoder.encode(picture)?,
        };
        self.since_key = if inter { self.since_key + 1 } else { 1 };
        // The reconstruction is kept only while the next frame predicts from it, so key
        // frames alone (an interval of 1) hold no copy.
        self.reference = (self.since_key < self.key_interval).then(|| coded.reconstruction.clone());
        Ok(coded)
    }
}

#[cfg(test)]
mod tests;
