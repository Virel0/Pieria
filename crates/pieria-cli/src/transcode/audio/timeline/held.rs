//! Blocks held back, copied.

use pieria_audio::Audio;
use pieria_core::audio::{Block, FloatBlock};

/// A block's samples, and what else it says.
pub(super) enum Held {
    Int(Vec<i32>, (u32, u8, u8, usize)),
    Float(Vec<f32>, (u32, u8, usize)),
}

impl Held {
    pub(super) fn of(audio: &Audio<'_>) -> Self {
        match audio {
            Audio::Int(b) => {
                let form = (b.sample_rate, b.bits_per_sample, b.channels, b.len);
                Self::Int(b.samples.to_vec(), form)
            }
            Audio::Float(b) => Self::Float(b.samples.to_vec(), (b.sample_rate, b.channels, b.len)),
        }
    }

    pub(super) fn audio(&self) -> Audio<'_> {
        match self {
            Self::Int(samples, (sample_rate, bits_per_sample, channels, len)) => {
                Audio::Int(Block {
                    sample_rate: *sample_rate,
                    bits_per_sample: *bits_per_sample,
                    channels: *channels,
                    len: *len,
                    samples,
                })
            }
            Self::Float(samples, (sample_rate, channels, len)) => Audio::Float(FloatBlock {
                sample_rate: *sample_rate,
                channels: *channels,
                len: *len,
                samples,
            }),
        }
    }
}
