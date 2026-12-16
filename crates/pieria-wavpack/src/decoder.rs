//! Putting blocks together into frames: a mono or stereo stream's frame is one block; a
//! multichannel stream's runs from a block flagged initial to one flagged final, each block one
//! or two of its channels in order (the document's section 1.0). A hybrid block may come with
//! its correction block, whose header is the same but for its size and checksum.

pub use pieria_core::audio::{Block, FloatBlock};
use pieria_core::{Error, Limits};

use crate::block::{Decoded, decode};
use crate::correction::correction;
use crate::header::Header;

/// The most samples per channel a block holds (the document's section 1.0).
pub const MAX_BLOCK_SAMPLES: u32 = 131_072;

/// A decoded frame's samples.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Samples<'a> {
    /// Integers at the stream's bytes per sample: 8, 16, 24 or 32 bits.
    Int(Block<'a>),
    /// 32-bit floats.
    Float(FloatBlock<'a>),
}

/// A decoded frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame<'a> {
    /// Its samples, planar, in the order its blocks give the channels.
    pub samples: Samples<'a>,
    /// Its channel mask, as WAV's `dwChannelMask` names speakers, or 0 where the stream gives
    /// none.
    pub mask: u32,
}

/// Decodes WavPack blocks into frames, reusing its buffers from frame to frame.
#[derive(Debug, Clone)]
pub struct Decoder {
    limits: Limits,
    /// The frame being put together: each channel's samples, planar.
    planar: Vec<i32>,
    floats: Vec<f32>,
    /// A block's samples, interleaved.
    block: Vec<i32>,
    /// A hybrid block's corrections, interleaved.
    spare: Vec<i32>,
    /// The frame's shape, once its first block is decoded.
    frame: Option<Shape>,
    /// Channels filled so far.
    filled: usize,
}

/// What a frame's first block fixes.
#[derive(Debug, Clone, Copy)]
struct Shape {
    channels: usize,
    mask: u32,
    len: usize,
    bytes: u8,
    float: bool,
    sample_rate: u32,
}

impl Decoder {
    /// A decoder within `limits`.
    pub fn new(limits: Limits) -> Self {
        Self {
            limits,
            planar: Vec::new(),
            floats: Vec::new(),
            block: Vec::new(),
            spare: Vec::new(),
            frame: None,
            filled: 0,
        }
    }

    /// Decodes the block `header` and `body` describe, and gives the frame it completes. A block
    /// without audio gives nothing; a block that breaks off a frame drops it.
    pub fn block(&mut self, header: &Header, body: &[u8]) -> Result<Option<Frame<'_>>, Error> {
        self.block_corrected(header, body, None)
    }

    /// [`Decoder::block`], a hybrid block with the block of its correction file that matches
    /// it, given as its header and body: the two decode to the lossless samples. A correction
    /// block whose index, length or flags differ from the block's is no match, and the block
    /// decodes without it, as one without a correction file does.
    pub fn block_corrected(
        &mut self,
        header: &Header,
        body: &[u8],
        correction: Option<(Header, &[u8])>,
    ) -> Result<Option<Frame<'_>>, Error> {
        let correction = correction.filter(|(c, _)| matches(header, c));
        if header.samples == 0 {
            return Ok(None);
        }
        if header.samples > MAX_BLOCK_SAMPLES {
            return Err(invalid("a WavPack block over 131,072 samples"));
        }
        if header.initial() {
            self.frame = None;
        }
        let shape = self.frame;
        let result = self.decode_into(header, body, correction, shape);
        if result.is_err() {
            self.frame = None;
        }
        let done = result?;
        if !done {
            return Ok(None);
        }
        let Some(shape) = self.frame.take() else {
            return Ok(None);
        };
        Ok(Some(self.finished(shape)))
    }

    /// Decodes a block into the frame, and says whether the frame is complete.
    fn decode_into(
        &mut self,
        header: &Header,
        body: &[u8],
        correction: Option<(Header, &[u8])>,
        shape: Option<Shape>,
    ) -> Result<bool, Error> {
        let n = header.samples as usize;
        self.limits.allocation(n as u64 * 8, 0)?;
        let correction = correction
            .map(|(c, data)| self::correction(data, c.crc))
            .transpose()?;
        let decoded = decode(
            header,
            body,
            correction.as_ref(),
            &mut self.block,
            &mut self.spare,
        )?;
        let shape = match shape {
            Some(s) => s,
            None if header.initial() => self.start(header, &decoded, n)?,
            None => return Err(invalid("a WavPack block in the middle of a frame")),
        };
        if n != shape.len
            || header.bytes_per_sample() != shape.bytes
            || header.float() != shape.float
        {
            return Err(invalid("WavPack blocks of one frame that differ"));
        }
        let width = usize::from(decoded.channels);
        if self.filled + width > shape.channels {
            return Err(invalid("a WavPack frame with more channels than it says"));
        }
        let stereo = self
            .planar
            .get_mut(self.filled * n..(self.filled + 2) * n)
            .and_then(|both| both.split_at_mut_checked(n))
            .filter(|_| width == 2 && !shape.float);
        if let Some((left, right)) = stereo {
            // A stereo block's two channels in one pass over its frames.
            let (pairs, _) = self.block.as_chunks::<2>();
            for (([a, b], l), r) in pairs.iter().zip(left).zip(right) {
                (*l, *r) = (*a, *b);
            }
        } else {
            for c in 0..width {
                let column = self.block.iter().skip(c).step_by(width);
                let at = (self.filled + c) * n;
                if shape.float {
                    let to = self.floats.get_mut(at..at + n).unwrap_or_default();
                    for (to, &bits) in to.iter_mut().zip(column) {
                        *to = f32::from_bits(bits as u32);
                    }
                } else {
                    let to = self.planar.get_mut(at..at + n).unwrap_or_default();
                    for (to, &s) in to.iter_mut().zip(column) {
                        *to = s;
                    }
                }
            }
        }
        self.filled += width;
        self.frame = Some(shape);
        if !header.last() {
            return Ok(false);
        }
        if self.filled != shape.channels {
            self.frame = None;
            return Err(invalid("a WavPack frame with fewer channels than it says"));
        }
        Ok(true)
    }

    /// Starts a frame with its first block.
    fn start(&mut self, header: &Header, decoded: &Decoded, n: usize) -> Result<Shape, Error> {
        let (channels, mask) = match decoded.channel_info {
            Some((count, mask)) if count > 0 => (usize::from(count), mask),
            Some(_) => return Err(invalid("a WavPack channel count of 0")),
            None => (usize::from(decoded.channels), 0),
        };
        let sample_rate = header
            .sample_rate()
            .or(decoded.sample_rate)
            .ok_or(invalid("a WavPack stream without its sample rate"))?;
        let float = header.float();
        let bytes = (channels * n) as u64 * 4;
        self.limits.allocation(bytes, 0)?;
        if float {
            self.floats.resize(channels * n, 0.0);
        } else {
            self.planar.resize(channels * n, 0);
        }
        self.filled = 0;
        Ok(Shape {
            channels,
            mask,
            len: n,
            bytes: header.bytes_per_sample(),
            float,
            sample_rate,
        })
    }

    fn finished(&self, shape: Shape) -> Frame<'_> {
        let total = shape.channels * shape.len;
        let channels = u8::try_from(shape.channels).unwrap_or(u8::MAX);
        let samples = if shape.float {
            Samples::Float(FloatBlock {
                sample_rate: shape.sample_rate,
                channels,
                len: shape.len,
                samples: self.floats.get(..total).unwrap_or_default(),
            })
        } else {
            Samples::Int(Block {
                sample_rate: shape.sample_rate,
                bits_per_sample: shape.bytes * 8,
                channels,
                len: shape.len,
                samples: self.planar.get(..total).unwrap_or_default(),
            })
        };
        Frame {
            samples,
            mask: shape.mask,
        }
    }
}

/// Whether `correction` is the correction block of `block`: the same place, length and flags.
fn matches(block: &Header, correction: &Header) -> bool {
    correction.block_index == block.block_index
        && correction.samples == block.samples
        && correction.flags == block.flags
}

fn invalid(what: &'static str) -> Error {
    Error::Invalid { at: 0, what }
}
