//! Encoding AC-3 and E-AC-3, from the guidance of ETSI TS 102 366, clause 7, and the syntax of
//! clauses 4 and annex E.
//!
//! An [`Encoder`] takes planar `f32` blocks of any length, full scale at 1, with the channels in
//! the order its [`Layout`](crate::Layout) gives (table 4.3's, LFE last), and hands out each
//! frame of 1536 samples per channel as it is made: one raw `.ac3` or `.eac3` stream, one MP4
//! sample or one Matroska block each. The decoded stream starts [`PRIMING`] samples late, as the
//! transform's overlap needs; [`Encoder::finish`] pads the end with silence until every sample
//! given has been coded. E-AC-3 frames are independent substream 0, six blocks each.
//!
//! Each frame goes through 7.2's steps: transient detection and block switching, the forward
//! transform, rematrixing in 2/0 mode, exponents with a strategy chosen by counting bits,
//! the parametric bit allocation with its SNR offset searched to fill the frame, and the
//! quantized mantissas. Coupling, spectral extension and the adaptive hybrid transform aren't
//! used. A frame depends on its own samples alone. `docs/decisions/ac3-encoder.md` says what is
//! chosen and why.

use pieria_core::audio::FloatBlock;
use pieria_core::{Error, Limits};

mod allocate;
mod exponents;
mod fill;
mod frame;
mod mantissas;
mod mdct;
mod rematrix;
mod settings;
mod strategy;
mod syntax;
mod transient;
mod writer;

pub use settings::{AC3_BIT_RATES, Kind, MIN_BIT_RATE, Settings};

use frame::{FrameEncoder, LOOKBACK, SPAN};

use crate::decoder::FRAME_SAMPLES;
use crate::imdct::BLOCK;

/// Samples of silence a decoded stream starts with before the first sample given: the
/// transform's 256-sample overlap.
pub const PRIMING: usize = BLOCK;

/// Where a frame's new samples start in each channel's buffer: after the filter's look-back and
/// the half window before them.
const NEW: usize = LOOKBACK + BLOCK;

/// Encodes audio to AC-3 or E-AC-3 frames, a block at a time.
#[derive(Debug)]
pub struct Encoder {
    frames: FrameEncoder,
    settings: Settings,
    /// Each channel's [`SPAN`] samples, one after another: what the next frame is made from.
    pcm: Vec<f32>,
    /// New samples per channel waiting in `pcm`.
    held: usize,
    /// The next frame's number.
    index: u64,
    /// Samples per channel given so far.
    given: u64,
    /// The last frame's bytes, reused.
    out: Vec<u8>,
}

impl Encoder {
    /// An encoder for the stream `settings` describe. Its memory is fixed, about 200 KB,
    /// checked against `limits`.
    pub fn new(settings: Settings, limits: &Limits) -> Result<Self, Error> {
        settings.check()?;
        let channels = settings.layout.channels();
        limits.allocation(200 * 1024, 0)?;
        Ok(Self {
            frames: FrameEncoder::new(settings),
            settings,
            pcm: vec![0.0; channels * SPAN],
            held: 0,
            index: 0,
            given: 0,
            out: Vec::with_capacity(4096),
        })
    }

    /// The settings.
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Adds `block`, which must have the settings' channels and sample rate; calls `each` with
    /// every frame it completes. Samples past full scale are clipped, and those that aren't
    /// numbers taken as silence.
    pub fn push(
        &mut self,
        block: &FloatBlock<'_>,
        mut each: impl FnMut(&[u8]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let channels = self.settings.layout.channels();
        if usize::from(block.channels) != channels || block.sample_rate != self.settings.sample_rate
        {
            return Err(Error::Invalid {
                at: self.given,
                what: "a block whose channels or sample rate differ from the encoder's",
            });
        }
        if block.samples.len() < channels * block.len {
            return Err(Error::Invalid {
                at: self.given,
                what: "a block with fewer samples than it says",
            });
        }
        let mut done = 0;
        while done < block.len {
            let take = (FRAME_SAMPLES - self.held).min(block.len - done);
            for (c, to) in self.pcm.as_chunks_mut::<SPAN>().0.iter_mut().enumerate() {
                let from = block
                    .samples
                    .get(c * block.len + done..c * block.len + done + take);
                let at = NEW + self.held;
                if let (Some(from), Some(to)) = (from, to.get_mut(at..at + take)) {
                    for (t, &f) in to.iter_mut().zip(from) {
                        *t = if f.is_nan() { 0.0 } else { f.clamp(-1.0, 1.0) };
                    }
                }
            }
            self.held += take;
            done += take;
            self.given += take as u64;
            if self.held == FRAME_SAMPLES {
                self.flush(&mut each)?;
            }
        }
        Ok(())
    }

    /// Encodes what's left, padded with silence, in as many frames as it takes for every sample
    /// given to come out of a decoder after the [`PRIMING`]; calls `each` with them. Gives the
    /// number of frames in the stream.
    pub fn finish(
        mut self,
        mut each: impl FnMut(&[u8]) -> Result<(), Error>,
    ) -> Result<u64, Error> {
        let needed = (self.given + PRIMING as u64).div_ceil(FRAME_SAMPLES as u64);
        while self.index < needed {
            for to in self.pcm.as_chunks_mut::<SPAN>().0 {
                if let Some(rest) = to.get_mut(NEW + self.held..) {
                    rest.fill(0.0);
                }
            }
            self.flush(&mut each)?;
        }
        Ok(self.index)
    }

    /// Encodes the buffer as the next frame, hands it to `each`, and keeps the last half window
    /// and the look-back for the frame after.
    fn flush(&mut self, each: &mut impl FnMut(&[u8]) -> Result<(), Error>) -> Result<(), Error> {
        let out = std::mem::take(&mut self.out);
        self.out = self.frames.encode(&self.pcm, self.index, out)?;
        each(&self.out)?;
        for channel in self.pcm.as_chunks_mut::<SPAN>().0 {
            channel.copy_within(FRAME_SAMPLES.., 0);
        }
        self.held = 0;
        self.index += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
