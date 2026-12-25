//! Encoding FLAC (RFC 9639): planar `i32` blocks in, a native FLAC stream or a container's
//! frames out.
//!
//! An [`Encoder`] takes blocks of any length, gathers them into blocks of the settings' size,
//! and hands out each frame as it's made, for a FLAC file or one frame per Matroska block or MP4
//! sample. [`Encoder::finish`] writes the last, shorter block and gives the final STREAMINFO:
//! its block and frame sizes, sample count and the MD5 of the audio. [`file_header`] writes a
//! native file's start, [`codec_private`] what a container's track carries.
//!
//! Each frame is checked by nothing here but the arithmetic: residuals are worked out exactly in
//! 64 bits, and a predictor whose residual wouldn't fit what a subframe holds isn't used.
//! `docs/decisions/flac-encoder.md` says what each compression level does.

use pieria_core::audio::Block;
use pieria_core::{Error, Limits, Threads};
use pieria_headers::flac::StreamInfo;

use crate::md5::Md5;

mod batch;
mod frame;
mod header;
mod lpc;
mod metadata;
mod residual;
mod rice;
mod settings;
mod subframe;
mod writer;

pub use metadata::{STREAMINFO_AT, codec_private, file_header, stream_info_block};
pub use settings::Settings;

use batch::{Job, Worker};
use settings::Tools;

/// Frames in a batch for each thread, where there are several: enough that starting the threads
/// costs little beside the work.
const PER_THREAD: usize = 8;

/// The most frames in a batch, unless there are more threads, so the samples waiting (32 KiB a
/// stereo frame) don't grow with the threads.
const MOST_PER_BATCH: usize = 32;

/// A frame the encoder made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame<'a> {
    /// The frame, header to CRC.
    pub data: &'a [u8],
    /// Its first sample's number in the stream, counting from 0.
    pub first_sample: u64,
    /// Samples per channel in it.
    pub samples: u32,
}

/// Encodes audio to FLAC frames, a block at a time, on one thread or several.
///
/// With more than one thread, whole frames wait in a batch, a few for each thread, which the
/// threads then encode; the frames and the STREAMINFO are the same, byte for byte, whatever the
/// threads.
#[derive(Debug)]
pub struct Encoder {
    settings: Settings,
    tools: Tools,
    /// Samples waiting to be encoded, frame after frame, each planar: frame `f`'s channel `c`
    /// from `(f × channels + c) × block_size`.
    pending: Vec<i32>,
    /// Whole frames in `pending`, and samples per channel in the frame after them.
    whole: usize,
    held: usize,
    /// Frames in a batch.
    batch: usize,
    /// The next frame's number.
    frames: u32,
    /// Samples per channel encoded so far.
    samples: u64,
    md5: Md5,
    /// The smallest and largest frames so far, in bytes.
    frame_sizes: Option<(u32, u32)>,
    /// One for each thread.
    workers: Vec<Worker>,
}

impl Encoder {
    /// An encoder for the stream `settings` describes, on the calling thread. Its buffers, a
    /// block for each channel a few times over, are sized within `limits`.
    pub fn new(settings: Settings, limits: &Limits) -> Result<Self, Error> {
        Self::with_threads(settings, limits, Threads::ONE)
    }

    /// An encoder that encodes on `threads` threads, started for each batch of frames and joined
    /// before [`Encoder::push`] or [`Encoder::finish`] returns.
    pub fn with_threads(
        settings: Settings,
        limits: &Limits,
        threads: Threads,
    ) -> Result<Self, Error> {
        settings.check()?;
        let threads = threads.get();
        let batch = if threads > 1 {
            (threads * PER_THREAD).min(MOST_PER_BATCH.max(threads))
        } else {
            1
        };
        let block = u64::from(settings.block_size);
        // Blocks of 4-byte samples: the pending ones, and their frames written at worst; for each
        // thread a signal and a residual for each channel (for stereo, each of left, right, mid
        // and side), and three to try predictors in; and two of 8-byte numbers, the window and
        // the windowed block.
        let channels = u64::from(settings.channels);
        let per_thread = block * 4 * (2 * channels.max(4) + 3) + block * 16;
        let waiting = block * 4 * 2 * channels * batch as u64;
        limits.allocation(waiting + per_thread * threads as u64, 0)?;
        let frame = usize::from(settings.block_size) * usize::from(settings.channels);
        Ok(Self {
            settings,
            tools: Tools::level(settings.level),
            pending: vec![0; batch * frame],
            whole: 0,
            held: 0,
            batch,
            frames: 0,
            samples: 0,
            md5: Md5::new(),
            frame_sizes: None,
            workers: (0..threads).map(|_| Worker::default()).collect(),
        })
    }

    /// Numbers the frames from `frame`, for an encoder given a stream's samples from `frame`
    /// whole blocks on: each frame is then the one an encoder given the whole stream makes, its
    /// number with it. Made for a new encoder, before its first block; the STREAMINFO still
    /// counts only what this encoder was given.
    pub fn numbered_from(mut self, frame: u32) -> Self {
        self.frames = frame;
        self
    }

    /// The STREAMINFO for what has been encoded so far; for a file's start before the audio is
    /// known, as [`file_header`] takes it.
    pub fn stream_info(&self) -> StreamInfo {
        let s = &self.settings;
        StreamInfo {
            min_block_size: s.block_size,
            max_block_size: s.block_size,
            min_frame_size: self.frame_sizes.map(|(low, _)| low),
            max_frame_size: self.frame_sizes.map(|(_, high)| high),
            sample_rate: s.sample_rate,
            channels: s.channels,
            bits_per_sample: s.bits_per_sample,
            total_samples: (self.samples > 0).then_some(self.samples),
            md5: [0; 16],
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
        let size = usize::from(self.settings.block_size);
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

    /// Encodes what's left, the last frame shorter where it isn't a whole block, calling `each`
    /// with every frame, and gives the final STREAMINFO.
    pub fn finish(
        mut self,
        mut each: impl FnMut(Frame<'_>) -> Result<(), Error>,
    ) -> Result<StreamInfo, Error> {
        if self.whole > 0 || self.held > 0 {
            self.flush(&mut each)?;
        }
        let mut info = self.stream_info();
        info.md5 = self.md5.finish();
        Ok(info)
    }

    /// Refuses a block that doesn't match the settings or holds a sample outside its bit depth.
    fn check(&self, block: &Block<'_>) -> Result<(), Error> {
        let s = &self.settings;
        let waiting = self.whole * usize::from(s.block_size) + self.held;
        let at = self.samples + waiting as u64;
        if block.channels != s.channels
            || block.bits_per_sample != s.bits_per_sample
            || block.sample_rate != s.sample_rate
        {
            return Err(Error::Invalid {
                at,
                what: "a block whose channels, bit depth or sample rate differ from the encoder's",
            });
        }
        let top = 1i64 << (s.bits_per_sample - 1);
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

    /// Encodes the pending frames, the last shorter if `held` says so, and hands each to `each`
    /// in order.
    fn flush(
        &mut self,
        each: &mut impl FnMut(Frame<'_>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let size = usize::from(self.settings.block_size);
        let channels = usize::from(self.settings.channels);
        let n = self.held;
        if n > 0 {
            // A last, shorter block: each channel's samples moved up against the one before.
            let at = self.whole * channels * size;
            for c in 1..channels {
                let from = at + c * size;
                self.pending.copy_within(from..from + n, at + c * n);
            }
        }
        let job = Job {
            settings: &self.settings,
            tools: &self.tools,
            pending: &self.pending,
            count: self.whole + usize::from(n > 0),
            last: if n > 0 { n } else { size },
            number: self.frames,
        };
        batch::encode(&mut self.workers, &job, &mut self.md5)?;
        self.whole = 0;
        self.held = 0;
        for (data, n) in batch::frames(&self.workers) {
            if self.frames > i32::MAX as u32 {
                return Err(Error::Unsupported {
                    at: self.samples,
                    what: "more frames than a frame number holds",
                });
            }
            let len = u32::try_from(data.len()).unwrap_or(u32::MAX);
            self.frame_sizes = Some(match self.frame_sizes {
                Some((low, high)) => (low.min(len), high.max(len)),
                None => (len, len),
            });
            let frame = Frame {
                data,
                first_sample: self.samples,
                samples: n as u32,
            };
            self.frames += 1;
            self.samples += n as u64;
            each(frame)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
