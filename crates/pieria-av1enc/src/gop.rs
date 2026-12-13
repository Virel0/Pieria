//! A group of pictures: a key frame, then inter frames each predicting from the frame before,
//! with a key frame again every so many frames.

use pieria_core::{Error, Limits};

use crate::encoder::{Encoded, Encoder, Picture, Settings};

/// Encodes a sequence of pictures: a key frame every `key_interval` frames, the first
/// included, and inter frames between, each predicting from the reconstruction of the frame
/// before.
#[derive(Debug, Clone)]
pub struct Gop {
    encoder: Encoder,
    key_interval: u32,
    /// Frames coded since the last key frame, that one included.
    since_key: u32,
    /// The reconstruction of the frame before.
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

    /// The encoder, for its sequence header and configuration record.
    pub fn encoder(&self) -> &Encoder {
        &self.encoder
    }

    /// Encodes the next picture: a key frame at the start of each interval, else an inter
    /// frame.
    pub fn encode(&mut self, picture: &Picture<'_>) -> Result<Encoded, Error> {
        let coded = match self.reference.as_ref() {
            Some(reference) if self.since_key < self.key_interval => {
                self.encoder.encode_inter(picture, reference)?
            }
            _ => {
                self.since_key = 0;
                self.encoder.encode(picture)?
            }
        };
        self.since_key += 1;
        self.reference = Some(coded.reconstruction.clone());
        Ok(coded)
    }
}
