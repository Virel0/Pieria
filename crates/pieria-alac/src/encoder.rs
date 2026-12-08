//! Encoding ALAC: planar `i32` blocks in, frames out, each frame one MP4 sample or Matroska
//! block, with the setup data ([`Config`]) a container's track carries.
//!
//! The encoder writes only the forms `docs/observations/alac-*.md` saw both encoders write and
//! both decoders read: frames of the setup's length (the last one shorter, giving its own),
//! the elements and channel order the cookie description gives for each channel count, low
//! bytes for 24- and 32-bit audio, a pair mixed with shift 2, predictor mode 0 with history
//! factor 4, and the entropy coder's settings 40, 10 and 14. `docs/decisions/alac-encoder.md`
//! says how each frame is chosen.

use pieria_core::audio::Block;
use pieria_core::{Error, Limits, Threads};

use crate::config::Config;

mod analysis;
mod element;
mod frame;
mod parallel;
mod predict;
mod rice;
mod writer;

use element::CODER;
use frame::{Job, Worker};

/// The longest frame Apple's decoder takes, and the length both encoders write.
pub const FRAME_LENGTH: u32 = 4096;

/// Frames in a batch for each thread, where there are several: enough that starting the
/// threads costs little beside the work.
const PER_THREAD: usize = 8;

/// The most frames in a batch, unless there are more threads: past 4 threads each gets fewer
/// than [`PER_THREAD`], so the batch's samples (32 KiB a stereo frame) and its frames
/// don't grow with the threads, and peak memory stays under ffmpeg's.
const MOST_PER_BATCH: usize = 32;

/// What to encode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    /// Samples per second, 1 or more.
    pub sample_rate: u32,
    /// How many channels, 1 to 8, in the order Apple's cookie description gives for their
    /// count (C; L R; C L R; C L R Cs; C L R Ls Rs; C L R Ls Rs LFE; C L R Ls Rs Cs LFE;
    /// C Lc Rc L R Ls Rs LFE).
    pub channels: u8,
    /// Bits per sample: 16, 20, 24 or 32.
    pub bit_depth: u8,
    /// Samples per channel in a frame, 1 to [`FRAME_LENGTH`].
    pub frame_length: u32,
}

impl Settings {
    /// Settings for `channels` channels of `bit_depth` bits at `sample_rate`, in frames of
    /// [`FRAME_LENGTH`].
    pub fn new(sample_rate: u32, channels: u8, bit_depth: u8) -> Self {
        Self {
            sample_rate,
            channels,
            bit_depth,
            frame_length: FRAME_LENGTH,
        }
    }

    fn check(&self) -> Result<(), Error> {
        let bad = |what| Err(Error::Unsupported { at: 0, what });
        if !matches!(self.bit_depth, 16 | 20 | 24 | 32) {
            return bad("ALAC at a bit depth other than 16, 20, 24 or 32");
        }
        if !(1..=8).contains(&self.channels) {
            return bad("ALAC with no channels or more than 8");
        }
        if self.sample_rate == 0 || !(1..=FRAME_LENGTH).contains(&self.frame_length) {
            return bad("ALAC without a sample rate, or with frames over 4,096 samples");
        }
        Ok(())
    }
}

/// A frame the encoder made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame<'a> {
    /// The frame.
    pub data: &'a [u8],
    /// Its first sample's number in the stream, counting from 0.
    pub first_sample: u64,
    /// Samples per channel in it.
    pub samples: u32,
}

/// Encodes audio to ALAC frames, a block at a time, on one thread or several.
///
/// With more than one thread, whole frames wait in a batch, a few for each thread, and each
/// thread encodes a share of the batch; frames are independent, so they are the same, byte for
/// byte, whatever the threads.
#[derive(Debug)]
pub struct Encoder {
    settings: Settings,
    /// Samples waiting to be encoded, frame after frame, each planar: frame `f`'s channel `c`
    /// from `(f × channels + c) × frame_length`.
    pending: Vec<i32>,
    /// Whole frames in `pending`, and samples per channel in the frame after them.
    whole: usize,
    held: usize,
    /// Frames in a batch.
    batch: usize,
    /// Samples per channel encoded so far.
    samples: u64,
    /// Bytes of frames so far, and the largest frame.
    bytes: u64,
    largest: u32,
    /// One for each thread.
    workers: Vec<Worker>,
}

impl Encoder {
    /// An encoder for the stream `settings` describes, on the calling thread. Its buffers, a
    /// frame for each channel a few times over, are sized within `limits`.
    pub fn new(settings: Settings, limits: &Limits) -> Result<Self, Error> {
        Self::with_threads(settings, Threads::ONE, limits)
    }

    /// An encoder that encodes on `threads` threads, started for each batch of frames and
    /// joined before [`Encoder::push`] or [`Encoder::finish`] returns.
    pub fn with_threads(
        settings: Settings,
        threads: Threads,
        limits: &Limits,
    ) -> Result<Self, Error> {
        settings.check()?;
        let threads = threads.get();
        let batch = if threads > 1 {
            (threads * PER_THREAD).min(MOST_PER_BATCH.max(threads))
        } else {
            1
        };
        let frame = u64::from(settings.frame_length);
        let channels = u64::from(settings.channels);
        // The pending frames; for each thread two channels' high bits, low bits, residuals and
        // a trial, its frames written at worst, and the window and windowed differences in
        // 8-byte numbers.
        let per_thread = frame * 4 * (channels * (batch / threads) as u64 + 9) + frame * 16;
        limits.allocation(
            frame * 4 * channels * batch as u64 + per_thread * threads as u64,
            0,
        )?;
        Ok(Self {
            settings,
            pending: vec![
                0;
                batch * settings.frame_length as usize * usize::from(settings.channels)
            ],
            whole: 0,
            held: 0,
            batch,
            samples: 0,
            bytes: 0,
            largest: 0,
            workers: (0..threads).map(|_| Worker::default()).collect(),
        })
    }

    /// The setup for what has been encoded so far; before any frame, the largest frame and
    /// bit rate are 0, unknown.
    pub fn config(&self) -> Config {
        let s = &self.settings;
        let seconds = self.samples as f64 / f64::from(s.sample_rate);
        let rate = if seconds > 0.0 {
            (self.bytes as f64 * 8.0 / seconds)
                .round()
                .min(f64::from(u32::MAX)) as u32
        } else {
            0
        };
        Config {
            frame_length: s.frame_length,
            bit_depth: s.bit_depth,
            pb: CODER.pb as u8,
            mb: CODER.mb as u8,
            kb: CODER.kb as u8,
            channels: s.channels,
            max_frame_bytes: self.largest,
            average_bit_rate: rate,
            sample_rate: s.sample_rate,
            layout: None,
        }
    }

    /// Adds `block`, which must have the settings' channels, bit depth and sample rate, every
    /// sample within its bit depth; calls `each` with every frame it completes.
    pub fn push(
        &mut self,
        block: &Block<'_>,
        mut each: impl FnMut(Frame<'_>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        self.check(block)?;
        let size = self.settings.frame_length as usize;
        let channels = usize::from(block.channels);
        let mut done = 0;
        while done < block.len {
            let take = (size - self.held).min(block.len - done);
            for c in 0..channels {
                let from = block.channel(c).and_then(|s| s.get(done..done + take));
                let at = (self.whole * channels + c) * size + self.held;
                let to = self.pending.get_mut(at..at + take);
                if let (Some(from), Some(to)) = (from, to) {
                    to.copy_from_slice(from);
                }
            }
            self.held += take;
            done += take;
            if self.held == size {
                self.whole += 1;
                self.held = 0;
                if self.whole == self.batch {
                    self.flush(&mut each)?;
                }
            }
        }
        Ok(())
    }

    /// Encodes what's left as a last, shorter frame, calling `each` with it, and gives the
    /// final setup, with the largest frame and the average bit rate.
    pub fn finish(
        mut self,
        mut each: impl FnMut(Frame<'_>) -> Result<(), Error>,
    ) -> Result<Config, Error> {
        if self.whole > 0 || self.held > 0 {
            self.flush(&mut each)?;
        }
        Ok(self.config())
    }

    /// Refuses a block that doesn't match the settings or holds a sample outside its bit depth.
    fn check(&self, block: &Block<'_>) -> Result<(), Error> {
        let s = &self.settings;
        let at = self.samples + self.held as u64;
        if block.channels != s.channels
            || block.bits_per_sample != s.bit_depth
            || block.sample_rate != s.sample_rate
        {
            return Err(Error::Invalid {
                at,
                what: "a block whose channels, bit depth or sample rate differ from the encoder's",
            });
        }
        let top = 1i64 << (s.bit_depth - 1);
        for c in 0..usize::from(block.channels) {
            let samples = block.channel(c).ok_or(Error::Invalid {
                at,
                what: "a block with fewer samples than it says",
            })?;
            let (low, high) = samples
                .iter()
                .fold((i32::MAX, i32::MIN), |(lo, hi), &x| (lo.min(x), hi.max(x)));
            if !samples.is_empty() && (i64::from(low) < -top || i64::from(high) >= top) {
                return Err(Error::Invalid {
                    at,
                    what: "a sample outside the block's bit depth",
                });
            }
        }
        Ok(())
    }

    /// Encodes the pending frames, the last shorter if `held` says so, and hands each to
    /// `each` in order.
    fn flush(
        &mut self,
        each: &mut impl FnMut(Frame<'_>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let size = self.settings.frame_length as usize;
        let count = self.whole + usize::from(self.held > 0);
        let last = if self.held > 0 { self.held } else { size };
        let job = Job {
            settings: &self.settings,
            pending: &self.pending,
            count,
            last,
        };
        parallel::encode(&mut self.workers, &job)?;
        let mut first = self.samples;
        for worker in &self.workers {
            for (data, n) in worker.frames() {
                let len = u32::try_from(data.len()).unwrap_or(u32::MAX);
                self.largest = self.largest.max(len);
                self.bytes += u64::from(len);
                each(Frame {
                    data,
                    first_sample: first,
                    samples: n as u32,
                })?;
                first += n as u64;
            }
        }
        self.samples = first;
        self.whole = 0;
        self.held = 0;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
