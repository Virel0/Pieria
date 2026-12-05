//! Turning stored samples, interleaved as files and containers keep them, into planar blocks.

use pieria_core::audio::{Block, FloatBlock};
use pieria_core::{Error, Limits};

use crate::format::Encoding;

/// A block of decoded PCM: integers, or floats for float sources.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Audio<'a> {
    /// Integer samples at the stored width: 8, 16, 24 or 32 bits.
    Int(Block<'a>),
    /// Float samples, `f64` ones rounded to the nearest `f32`.
    Float(FloatBlock<'a>),
}

impl Audio<'_> {
    /// Samples per channel.
    pub fn len(&self) -> usize {
        match self {
            Self::Int(block) => block.len,
            Self::Float(block) => block.len,
        }
    }

    /// Whether the block holds no samples.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Decodes interleaved PCM of one encoding, reusing its buffers from block to block.
#[derive(Debug, Clone)]
pub struct Decoder {
    encoding: Encoding,
    channels: u8,
    sample_rate: u32,
    limits: Limits,
    ints: Vec<i32>,
    floats: Vec<f32>,
}

impl Decoder {
    /// A decoder of `channels` channels stored as `encoding`, at `sample_rate`, within
    /// `limits`.
    pub fn new(encoding: Encoding, channels: u8, sample_rate: u32, limits: Limits) -> Self {
        Self {
            encoding,
            channels,
            sample_rate,
            limits,
            ints: Vec::new(),
            floats: Vec::new(),
        }
    }

    /// Decodes the whole frames `data` holds (one sample of every channel each), planar. Bytes
    /// past the last whole frame are left out.
    pub fn decode(&mut self, data: &[u8]) -> Result<Audio<'_>, Error> {
        let channels = usize::from(self.channels);
        let width = usize::from(self.encoding.bytes());
        let len = data.len() / (channels * width).max(1);
        let total = len * channels;
        self.limits.allocation(total as u64 * 4, 0)?;
        let data = data.get(..total * width).unwrap_or_default();
        if self.encoding.is_float() {
            self.floats.resize(total, 0.0);
            float(data, self.encoding, channels, &mut self.floats);
            return Ok(Audio::Float(FloatBlock {
                sample_rate: self.sample_rate,
                channels: self.channels,
                len,
                samples: &self.floats,
            }));
        }
        self.ints.resize(total, 0);
        int(data, self.encoding, channels, &mut self.ints);
        Ok(Audio::Int(Block {
            sample_rate: self.sample_rate,
            bits_per_sample: self.encoding.bytes() * 8,
            channels: self.channels,
            len,
            samples: &self.ints,
        }))
    }
}

/// Integer samples of `data` into `out`, planar.
fn int(data: &[u8], encoding: Encoding, channels: usize, out: &mut [i32]) {
    let big = matches!(
        encoding,
        Encoding::Signed {
            big_endian: true,
            ..
        }
    );
    match (encoding.bytes(), big) {
        _ if encoding == Encoding::Unsigned8 => {
            planar(data, channels, out, |[b]| i32::from(b) - 128)
        }
        (1, _) => planar(data, channels, out, |[b]| i32::from(b as i8)),
        (2, false) => planar(data, channels, out, |b| i32::from(i16::from_le_bytes(b))),
        (2, true) => planar(data, channels, out, |b| i32::from(i16::from_be_bytes(b))),
        (3, false) => planar(data, channels, out, |[a, b, c]| {
            i32::from_le_bytes([0, a, b, c]) >> 8
        }),
        (3, true) => planar(data, channels, out, |[a, b, c]| {
            i32::from_be_bytes([a, b, c, 0]) >> 8
        }),
        (_, false) => planar(data, channels, out, i32::from_le_bytes),
        (_, true) => planar(data, channels, out, i32::from_be_bytes),
    }
}

/// Float samples of `data` into `out`, planar.
fn float(data: &[u8], encoding: Encoding, channels: usize, out: &mut [f32]) {
    let big = matches!(
        encoding,
        Encoding::Float {
            big_endian: true,
            ..
        }
    );
    match (encoding.bytes(), big) {
        (4, false) => planar(data, channels, out, f32::from_le_bytes),
        (4, true) => planar(data, channels, out, f32::from_be_bytes),
        (_, false) => planar(data, channels, out, |b| f64::from_le_bytes(b) as f32),
        (_, true) => planar(data, channels, out, |b| f64::from_be_bytes(b) as f32),
    }
}

/// Splits `data`, frames of `channels` samples of `B` bytes each, into `out`, one channel after
/// another, turning each sample's bytes into a value with `f`.
fn planar<T, const B: usize>(
    data: &[u8],
    channels: usize,
    out: &mut [T],
    f: impl Fn([u8; B]) -> T,
) {
    let frame = channels * B;
    let len = data.len() / frame.max(1);
    if len == 0 {
        return;
    }
    // Stereo, the most common, in one pass.
    if let (2, Some((left, right))) = (channels, out.split_at_mut_checked(len)) {
        let frames = data.chunks_exact(frame).zip(left.iter_mut().zip(right));
        for (bytes, (l, r)) in frames {
            if let (Some(&a), Some(&b)) = (bytes.first_chunk::<B>(), bytes.last_chunk::<B>()) {
                (*l, *r) = (f(a), f(b));
            }
        }
        return;
    }
    for (c, to) in out.chunks_exact_mut(len).enumerate() {
        let samples = data
            .chunks_exact(frame)
            .filter_map(|bytes| bytes.as_chunks::<B>().0.get(c));
        for (slot, &b) in to.iter_mut().zip(samples) {
            *slot = f(b);
        }
    }
}

#[cfg(test)]
mod tests;
