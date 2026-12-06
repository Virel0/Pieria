//! Folding channels down before encoding, as ffmpeg's `-ac N` does, or with the levels of
//! Melete's own stereo downmix (`docs/decisions/downmix.md`). ALAC holds integers, so the
//! weights are always scaled down together so that no output passes full scale, as ffmpeg
//! scales them for integer output.

use pieria_audio::Audio;
use pieria_core::audio::{Block, FloatBlock};
use pieria_downmix::{Downmix, Layout, Levels};

use crate::{Failure, failure};

/// A fold-down asked for, and the matrix once the stream's channels are known.
pub(super) struct Mixing {
    to: Layout,
    levels: Levels,
    built: Option<Downmix>,
    ints: Vec<i32>,
    floats: Vec<f32>,
}

impl Mixing {
    /// A fold-down to `to` with `levels`.
    pub(super) fn new(to: Layout, levels: Levels) -> Self {
        Self {
            to,
            levels,
            built: None,
            ints: Vec::new(),
            floats: Vec::new(),
        }
    }

    /// `audio` folded down, with its speakers; none where it already has the layout's count of
    /// channels. Fewer channels than that, which ffmpeg would spread out, are unsupported.
    pub(super) fn apply(
        &mut self,
        audio: &Audio<'_>,
        speakers: &[u32],
    ) -> Result<Option<(Audio<'_>, &'static [u32])>, Failure> {
        let (channels, len, rate) = match audio {
            Audio::Int(b) => (b.channels, b.len, b.sample_rate),
            Audio::Float(b) => (b.channels, b.len, b.sample_rate),
        };
        if usize::from(channels) == self.to.speakers().len() {
            return Ok(None);
        }
        let mix = match &self.built {
            Some(mix) => mix,
            None => self
                .built
                .insert(Downmix::new(speakers, self.to, self.levels, true).map_err(failure)?),
        };
        let out = mix.channels() as u8;
        Ok(Some(match audio {
            Audio::Int(b) => {
                let depth = mix.integers(b, &mut self.ints);
                let block = Block {
                    sample_rate: rate,
                    bits_per_sample: depth,
                    channels: out,
                    len,
                    samples: &self.ints,
                };
                (Audio::Int(block), mix.speakers())
            }
            Audio::Float(b) => {
                mix.floats(b, &mut self.floats);
                let block = FloatBlock {
                    sample_rate: rate,
                    channels: out,
                    len,
                    samples: &self.floats,
                };
                (Audio::Float(block), mix.speakers())
            }
        }))
    }
}

/// The layout `-ac N` folds to: 1, 2 or 6 channels.
pub(super) fn layout(channels: &str) -> Option<Layout> {
    match channels {
        "1" => Some(Layout::Mono),
        "2" => Some(Layout::Stereo),
        "6" => Some(Layout::Surround51),
        _ => None,
    }
}

/// Levels from `CENTRE,SURROUND,LFE`, each a number from 0 to 1.
pub(super) fn levels(text: &str) -> Option<Levels> {
    let mut parts = text.split(',').map(|p| p.trim().parse::<f64>().ok());
    let mut next = || parts.next().flatten().filter(|v| (0.0..=1.0).contains(v));
    let levels = Levels {
        centre: next()?,
        surround: next()?,
        lfe: next()?,
    };
    parts.next().is_none().then_some(levels)
}
