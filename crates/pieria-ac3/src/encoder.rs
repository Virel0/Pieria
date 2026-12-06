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
//! channel coupling where the channels share their high bands, the parametric bit allocation
//! with its SNR offset searched to fill the frame, and the quantized mantissas. Enhanced
//! coupling, spectral extension and the adaptive hybrid transform aren't used. A frame depends
//! on its own samples alone. `docs/decisions/ac3-encoder.md` says what is chosen and why.

use pieria_core::audio::FloatBlock;
use pieria_core::{Error, Limits, Threads};

mod allocate;
mod coupling;
mod exponents;
mod fill;
mod frame;
mod mantissas;
mod mdct;
mod parallel;
mod rematrix;
mod settings;
mod strategy;
mod syntax;
mod transient;
mod writer;

pub use settings::{AC3_BIT_RATES, Kind, MIN_BIT_RATE, Settings};

use frame::{FrameEncoder, LOOKBACK};

use crate::decoder::FRAME_SAMPLES;
use crate::imdct::BLOCK;

/// Samples of silence a decoded stream starts with before the first sample given: the
/// transform's 256-sample overlap.
pub const PRIMING: usize = BLOCK;

/// Where a frame's new samples start in each channel's buffer: after the filter's look-back and
/// the half window before them.
const NEW: usize = LOOKBACK + BLOCK;

/// How many frames each thread is given at a time: enough that starting the threads costs little
/// against the work, few enough that the samples held stay small (about 1.2 MB for 5.1 on four
/// threads).
const FRAMES_PER_THREAD: usize = 8;

/// Encodes audio to AC-3 or E-AC-3 frames, a block at a time.
#[derive(Debug)]
pub struct Encoder {
    /// One frame encoder for each thread.
    workers: Vec<FrameEncoder>,
    settings: Settings,
    /// Each channel's samples: the look-back and half window before the first frame held, then
    /// the new samples of up to `batch` frames.
    pcm: Vec<Vec<f32>>,
    /// New samples per channel held.
    held: usize,
    /// How many frames are encoded together: one, or a few for each thread.
    batch: usize,
    /// The next frame's number.
    index: u64,
    /// Samples per channel given so far.
    given: u64,
    /// The bytes of each frame of a batch, reused.
    out: Vec<Vec<u8>>,
}

impl Encoder {
    /// An encoder for the stream `settings` describe, on the calling thread. Its memory is
    /// fixed, about 200 KB, checked against `limits`.
    pub fn new(settings: Settings, limits: &Limits) -> Result<Self, Error> {
        Self::with_threads(settings, limits, Threads::ONE)
    }

    /// An encoder that makes frames on `threads` threads at once, a batch of a few frames each
    /// at a time, with the same bytes as on one (`docs/decisions/threads.md`). Its memory, about
    /// 200 KB and 50 KB per frame of a batch for 5.1, is checked against `limits`.
    pub fn with_threads(
        settings: Settings,
        limits: &Limits,
        threads: Threads,
    ) -> Result<Self, Error> {
        settings.check()?;
        let channels = settings.layout.channels();
        let count = threads.get();
        let batch = if count == 1 {
            1
        } else {
            count * FRAMES_PER_THREAD
        };
        let samples = NEW + batch * FRAME_SAMPLES;
        let bytes = 200 * 1024 * count + 4 * channels * samples + 4096 * batch;
        limits.allocation(bytes as u64, 0)?;
        Ok(Self {
            workers: (0..count).map(|_| FrameEncoder::new(settings)).collect(),
            settings,
            pcm: vec![vec![0.0; samples]; channels],
            held: 0,
            batch,
            index: 0,
            given: 0,
            out: vec![Vec::with_capacity(4096); batch],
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
        let room = self.batch * FRAME_SAMPLES;
        let mut done = 0;
        while done < block.len {
            let take = (room - self.held).min(block.len - done);
            for (c, to) in self.pcm.iter_mut().enumerate() {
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
            if self.held == room {
                self.flush(self.batch, &mut each)?;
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
            for channel in &mut self.pcm {
                if let Some(rest) = channel.get_mut(NEW + self.held..) {
                    rest.fill(0.0);
                }
            }
            let frames = (needed - self.index).min(self.batch as u64) as usize;
            self.flush(frames, &mut each)?;
        }
        Ok(self.index)
    }

    /// Encodes the first `frames` frames held, hands them to `each` in order, and keeps the
    /// look-back and half window before the next.
    fn flush(
        &mut self,
        frames: usize,
        each: &mut impl FnMut(&[u8]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let pcm: Vec<&[f32]> = self.pcm.iter().map(Vec::as_slice).collect();
        let out = self.out.get_mut(..frames).unwrap_or_default();
        parallel::encode(&mut self.workers, &pcm, self.index, out)?;
        for frame in out.iter() {
            each(frame)?;
        }
        let used = frames * FRAME_SAMPLES;
        for channel in &mut self.pcm {
            channel.copy_within(used..used + NEW, 0);
        }
        self.held = self.held.saturating_sub(used);
        self.index += frames as u64;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
