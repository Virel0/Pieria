//! A group of pictures: a key frame, then inter frames each predicting from the frame before,
//! with a key frame again every so many frames, at a constant quantizer or sized to a target
//! bit rate.

use pieria_core::{Error, Limits, Threads};

use crate::cdf::Cdfs;
use crate::coarse::Coarse;
use crate::encoder::{Coded, Encoded, Encoder, Picture, Previous, Settings};
use crate::plane::Plane;
use crate::preset::Preset;
use crate::rate::{Controller, Rate};
use crate::signal::Signal;
use crate::tiles::Tiling;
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
    /// The reconstruction of the frame before, while the next frame is an inter frame: the
    /// planes that frame was reconstructed in, not a copy, one allocation per plane, none
    /// larger than the luma plane [`Encoder::new`] checks against [`Limits`]'
    /// `max_allocation`.
    reference: Option<[Plane; 3]>,
    /// The CDFs the frame before saved, while the next frame is an inter frame that loads
    /// them.
    cdfs: Option<Box<Cdfs>>,
    /// The target bit rate's state; none at constant quality.
    rate: Option<Controller>,
    /// Small copies of the reference's luma plane, where the preset's search begins on them.
    coarse: Option<Coarse>,
    /// Whether it does ([`Preset::LIVE`]).
    live: bool,
}

impl Gop {
    /// A sequence of frames of `settings`, a key frame every `key_interval` frames (1 for key
    /// frames only); refused as [`Encoder::new`] refuses, or for an interval of 0.
    pub fn new(settings: Settings, key_interval: u32, limits: &Limits) -> Result<Self, Error> {
        Self::with_encoder(Encoder::new(settings, limits)?, key_interval)
    }

    /// A sequence as [`Gop::new`] makes, its frames split into tiles as `tiling` says;
    /// refused as [`Encoder::tiled`] refuses, or for an interval of 0.
    pub fn tiled(
        settings: Settings,
        key_interval: u32,
        tiling: &Tiling,
        limits: &Limits,
    ) -> Result<Self, Error> {
        Self::with_encoder(Encoder::tiled(settings, tiling, limits)?, key_interval)
    }

    fn with_encoder(encoder: Encoder, key_interval: u32) -> Result<Self, Error> {
        if key_interval == 0 {
            return Err(Error::Invalid {
                at: 0,
                what: "AV1 encoder key frame interval",
            });
        }
        Ok(Self {
            encoder,
            key_interval,
            since_key: 0,
            reference: None,
            cdfs: None,
            rate: None,
            coarse: None,
            live: false,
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

    /// The sequence coding each frame on up to `threads` threads, as
    /// [`Encoder::with_threads`] does; every count codes the same stream.
    pub fn with_threads(mut self, threads: Threads) -> Self {
        self.encoder = self.encoder.with_threads(threads);
        self
    }

    /// The sequence searching as hard as `preset` says, as [`Encoder::with_preset`] does.
    pub fn with_preset(mut self, preset: Preset) -> Self {
        self.live = preset.effort().live;
        self.encoder = self.encoder.with_preset(preset);
        self
    }

    /// The sequence giving each frame's reconstruction, as [`Encoder::with_reconstruction`]
    /// does; it isn't given at first.
    pub fn with_reconstruction(mut self) -> Self {
        self.encoder = self.encoder.with_reconstruction();
        self
    }

    /// The sequence whose headers say `signal` of the pictures, as [`Encoder::with_signal`] does.
    pub fn with_signal(mut self, signal: Signal) -> Result<Self, Error> {
        self.encoder = self.encoder.with_signal(signal)?;
        Ok(self)
    }

    /// Has the next picture be a key frame, whatever is left of the interval, which counts from
    /// it.
    pub fn start_group(&mut self) {
        self.since_key = self.key_interval;
    }

    /// The encoder, for its sequence header and configuration record.
    pub fn encoder(&self) -> &Encoder {
        &self.encoder
    }

    /// Encodes the next picture: a key frame at the start of each interval, else an inter
    /// frame. A picture that fails to code changes nothing, so the next one takes its place.
    pub fn encode(&mut self, picture: &Picture<'_>) -> Result<Encoded, Error> {
        let previous = self
            .reference
            .as_ref()
            .filter(|_| self.since_key < self.key_interval)
            .map(|planes| {
                let reference = self.encoder.reference(planes).ok_or(Error::Invalid {
                    at: 0,
                    what: "AV1 encoder reference planes",
                })?;
                let reference = match &self.coarse {
                    Some(coarse) => reference.with_coarse(coarse),
                    None => reference,
                };
                Ok(Previous {
                    reference,
                    cdfs: self.cdfs.as_deref(),
                })
            })
            .transpose()?;
        let inter = previous.is_some();
        let (coded, cdfs, planes) = match self.rate.as_mut() {
            Some(rate) => sized(&self.encoder, rate, picture, previous, self.key_interval)?,
            None => {
                let quantizer = self.encoder.settings().quantizer;
                self.encoder.encode_at(picture, previous, quantizer)?
            }
        };
        self.since_key = if inter { self.since_key + 1 } else { 1 };
        // The reconstruction is kept only while the next frame predicts from it, so key
        // frames alone (an interval of 1) hold none; the CDFs only while they carry. The
        // planes no frame predicts from go back to the encoder, for a later frame.
        let next_inter = self.since_key < self.key_interval;
        let depth = self.encoder.settings().bit_depth;
        let [luma, ..] = &planes;
        let visible = {
            let s = self.encoder.settings();
            (s.width as usize, s.height as usize)
        };
        self.coarse = (next_inter && self.live).then(|| Coarse::of(luma, visible, depth));
        let old = if next_inter {
            self.reference.replace(planes)
        } else {
            self.encoder.keep(planes);
            self.reference.take()
        };
        if let Some(old) = old {
            self.encoder.keep(old);
        }
        self.cdfs = (next_inter && self.encoder.carries_cdfs()).then(|| Box::new(cdfs));
        Ok(coded)
    }
}

/// Codes `picture`, a key frame without a `previous` frame, at the quantizer `rate` picks,
/// and counts its bits; a key frame that misses its target by more than half or twice is
/// coded once more at the quantizer the model then gives. The rate's state changes only once
/// the frame is coded.
fn sized(
    encoder: &Encoder,
    rate: &mut Controller,
    picture: &Picture<'_>,
    previous: Option<Previous<'_>>,
    interval: u32,
) -> Result<Coded, Error> {
    let key = previous.is_none();
    let mut state = rate.clone();
    state.steep(encoder.fast());
    let mut coded = encoder.encode_at(picture, previous, state.quantizer(key, interval))?;
    let bits = |c: &Coded| c.0.data.len() as f64 * 8.0;
    state.learn(key, coded.0.quantizer, bits(&coded));
    let target = state.target(key, interval);
    if key && (bits(&coded) < target / 2.0 || bits(&coded) > target * 2.0) {
        let q = state.key_again(interval, coded.0.quantizer, bits(&coded));
        if q != coded.0.quantizer {
            let again = encoder.encode_at(picture, None, q)?;
            encoder.keep(std::mem::replace(&mut coded, again).2);
            state.learn(key, coded.0.quantizer, bits(&coded));
        }
    }
    state.spend(key, interval, coded.0.quantizer, bits(&coded));
    *rate = state;
    Ok(coded)
}

#[cfg(test)]
mod tests;
