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
use pieria_core::{Error, Limits};
use pieria_headers::flac::StreamInfo;

use crate::md5::{BlockMd5, Md5};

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

use frame::FrameWriter;
use settings::Tools;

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

/// Encodes audio to FLAC frames, a block at a time.
#[derive(Debug)]
pub struct Encoder {
    settings: Settings,
    tools: Tools,
    /// Samples waiting for a whole block, planar: channel `c`'s from `c × block_size`.
    pending: Vec<i32>,
    /// Samples per channel in `pending`.
    held: usize,
    /// The next frame's number.
    frames: u32,
    /// Samples per channel encoded so far.
    samples: u64,
    md5: Md5,
    /// The smallest and largest frames so far, in bytes.
    frame_sizes: Option<(u32, u32)>,
    writer: FrameWriter,
}

impl Encoder {
    /// An encoder for the stream `settings` describes. Its buffers, a block for each channel a
    /// few times over, are sized within `limits`.
    pub fn new(settings: Settings, limits: &Limits) -> Result<Self, Error> {
        settings.check()?;
        let block = u64::from(settings.block_size);
        // Blocks of 4-byte samples: the pending one, a signal and a residual for each channel
        // (for stereo, each of left, right, mid and side), and three to try predictors in; and
        // two of 8-byte numbers, the window and the windowed block.
        let channels = u64::from(settings.channels);
        let blocks = channels + 2 * channels.max(4) + 3;
        limits.allocation(block * 4 * blocks + block * 16, 0)?;
        Ok(Self {
            settings,
            tools: Tools::level(settings.level),
            pending: vec![0; usize::from(settings.block_size) * usize::from(settings.channels)],
            held: 0,
            frames: 0,
            samples: 0,
            md5: Md5::new(),
            frame_sizes: None,
            writer: FrameWriter::default(),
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
        let mut done = 0;
        while done < block.len {
            let take = (size - self.held).min(block.len - done);
            for c in 0..usize::from(block.channels) {
                let from = block.channel(c).and_then(|s| s.get(done..done + take));
                let at = c * size + self.held;
                let to = self.pending.get_mut(at..at + take);
                if let (Some(from), Some(to)) = (from, to) {
                    to.copy_from_slice(from);
                }
            }
            self.held += take;
            done += take;
            if self.held == size {
                self.flush(&mut each)?;
            }
        }
        Ok(())
    }

    /// Encodes what's left as a last, shorter frame, calling `each` with it, and gives the final
    /// STREAMINFO.
    pub fn finish(
        mut self,
        mut each: impl FnMut(Frame<'_>) -> Result<(), Error>,
    ) -> Result<StreamInfo, Error> {
        if self.held > 0 {
            self.flush(&mut each)?;
        }
        let mut info = self.stream_info();
        info.md5 = self.md5.finish();
        Ok(info)
    }

    /// Refuses a block that doesn't match the settings or holds a sample outside its bit depth.
    fn check(&self, block: &Block<'_>) -> Result<(), Error> {
        let s = &self.settings;
        let at = self.samples + self.held as u64;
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

    /// Encodes the pending samples as a frame and hands it to `each`.
    fn flush(
        &mut self,
        each: &mut impl FnMut(Frame<'_>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let size = usize::from(self.settings.block_size);
        let n = self.held;
        let channels = usize::from(self.settings.channels);
        if n < size {
            // A last, shorter block: each channel's samples moved up against the one before.
            for c in 1..channels {
                self.pending.copy_within(c * size..c * size + n, c * n);
            }
        }
        let samples = self.pending.get(..n * channels).unwrap_or_default();
        let s = &self.settings;
        Block {
            sample_rate: s.sample_rate,
            bits_per_sample: s.bits_per_sample,
            channels: s.channels,
            len: n,
            samples,
        }
        .update_md5(&mut self.md5);
        if self.frames > i32::MAX as u32 {
            return Err(Error::Unsupported {
                at: self.samples,
                what: "more frames than a frame number holds",
            });
        }
        let header = header::Header {
            block_size: n as u32,
            sample_rate: s.sample_rate,
            channel_code: 0,
            bits_per_sample: s.bits_per_sample,
            number: self.frames,
        };
        let data = self.writer.encode(samples, &header, &self.tools);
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
        self.held = 0;
        each(frame)
    }
}

#[cfg(test)]
mod tests;
