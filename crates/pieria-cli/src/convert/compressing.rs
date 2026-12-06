//! Compressing before encoding, as Melete's dialogue mode has ffmpeg's `acompressor` do
//! (`docs/decisions/compressor.md`). ffmpeg's compressor works in floats, so the audio becomes
//! floats first, integers as their fraction of full scale, any fold-down happens in floats,
//! and what comes out is encoded as floats are: 24-bit samples.

use pieria_audio::Audio;
use pieria_compress::{Compressor, Settings};
use pieria_core::audio::FloatBlock;

use super::mixing::Mixing;
use crate::{Failure, failure};

/// The compressor asked for, made once the stream's rate is known.
pub(super) struct Compressing {
    settings: Settings,
    built: Option<Compressor>,
    floats: Vec<f32>,
    out: Vec<f32>,
    speakers: Vec<u32>,
}

impl Compressing {
    pub(super) fn new(settings: Settings) -> Self {
        Self {
            settings,
            built: None,
            floats: Vec::new(),
            out: Vec::new(),
            speakers: Vec::new(),
        }
    }

    /// `audio` as floats, folded down by `mixing` where asked, then compressed, with its
    /// speakers.
    pub(super) fn apply(
        &mut self,
        audio: &Audio<'_>,
        speakers: &[u32],
        mixing: Option<&mut Mixing>,
    ) -> Result<(Audio<'_>, &[u32]), Failure> {
        let block = match audio {
            Audio::Int(b) => {
                let scale = 1.0 / f64::from(1u32 << (b.bits_per_sample.clamp(1, 32) - 1)) as f32;
                self.floats.clear();
                self.floats
                    .extend(b.samples.iter().map(|&x| (f64::from(x) as f32) * scale));
                FloatBlock {
                    sample_rate: b.sample_rate,
                    channels: b.channels,
                    len: b.len,
                    samples: &self.floats,
                }
            }
            Audio::Float(b) => *b,
        };
        let floated = Audio::Float(block);
        let mixed = match mixing {
            Some(m) => m.apply(&floated, speakers)?,
            None => None,
        };
        let (source, out_speakers) = match &mixed {
            Some((Audio::Float(b), s)) => (*b, *s),
            _ => (block, speakers),
        };
        self.out.clear();
        self.out.extend_from_slice(source.samples);
        self.speakers.clear();
        self.speakers.extend_from_slice(out_speakers);
        let channels = usize::from(source.channels);
        let compressor = match &mut self.built {
            Some(c) => c,
            None => self
                .built
                .insert(Compressor::new(self.settings, source.sample_rate).map_err(failure)?),
        };
        compressor.process(&mut self.out, channels, source.len);
        let block = FloatBlock {
            sample_rate: source.sample_rate,
            channels: source.channels,
            len: source.len,
            samples: &self.out,
        };
        Ok((Audio::Float(block), &self.speakers))
    }
}
