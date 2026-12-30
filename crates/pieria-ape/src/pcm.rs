// Ported from Monkey's Audio, Copyright 2000-2027 Matthew T. Ashland, under the 3-clause BSD
// licence in this crate's LICENSE-MONKEYS-AUDIO.
//! Samples as a WAV file holds them, which a frame's checksum is of: the pairs of channels that
//! were coded as a middle and a difference turned back, and every sample in its own bytes.

use pieria_core::audio::{Block, FloatBlock};

use crate::header::Info;

/// Samples of every channel, planar: whole numbers, or floats.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Samples<'a> {
    /// Integers of the file's bit depth.
    Int(Block<'a>),
    /// Floats, from float files.
    Float(FloatBlock<'a>),
}

/// The pairs of channels coded as a middle and a difference.
fn pairs(channels: usize, bits: u8) -> &'static [usize] {
    match (channels, bits) {
        (2, _) => &[0],
        (_, 8 | 32) => &[],
        (4, _) => &[0, 2],
        (6 | 7, _) => &[0, 4],
        (8.., _) => &[0, 4, 6],
        _ => &[],
    }
}

/// Turns the pairs in `samples`, interleaved, back into channels.
pub(crate) fn unpair(samples: &mut [i32], info: &Info) {
    let channels = usize::from(info.channels);
    for &first in pairs(channels, info.bits_per_sample) {
        for block in samples.chunks_exact_mut(channels) {
            if let Some([middle, difference]) = block.get_mut(first..first + 2) {
                *middle = middle.wrapping_sub(*difference / 2);
                *difference = difference.wrapping_add(*middle);
            }
        }
    }
}

/// Appends `samples` to `out` as a WAV file of `bits` bits holds them, 8-bit ones unsigned.
pub(crate) fn pack(samples: &[i32], bits: u8, out: &mut Vec<u8>) {
    let start = out.len();
    out.resize(start + samples.len() * usize::from(bits / 8), 0);
    let out = out.get_mut(start..).unwrap_or_default();
    match bits {
        8 => {
            for (to, &sample) in out.iter_mut().zip(samples) {
                *to = (sample as u8).wrapping_add(128);
            }
        }
        16 => {
            for (to, &sample) in out.as_chunks_mut().0.iter_mut().zip(samples) {
                *to = (sample as i16).to_le_bytes();
            }
        }
        24 => {
            for (to, &sample) in out.as_chunks_mut().0.iter_mut().zip(samples) {
                let [a, b, c, _] = sample.to_le_bytes();
                *to = [a, b, c];
            }
        }
        _ => {
            for (to, &sample) in out.as_chunks_mut().0.iter_mut().zip(samples) {
                *to = sample.to_le_bytes();
            }
        }
    }
}

/// Planar samples unpacked from a frame's bytes, a piece at a time.
#[derive(Debug, Default)]
pub(crate) struct Unpacked {
    ints: Vec<i32>,
    floats: Vec<f32>,
}

impl Unpacked {
    /// The samples in `bytes`, packed by [`pack`].
    pub(crate) fn of(&mut self, bytes: &[u8], info: &Info) -> Samples<'_> {
        let channels = usize::from(info.channels).max(1);
        let len = bytes.len() / info.block_bytes().max(1);
        let (sample_rate, bits_per_sample) = (info.sample_rate, info.bits_per_sample);
        if info.float {
            planar(bytes, channels, len, &mut self.floats, |b: [u8; 4]| {
                float(u32::from_le_bytes(b))
            });
            return Samples::Float(FloatBlock {
                sample_rate,
                channels: info.channels,
                len,
                samples: &self.floats,
            });
        }
        let to = &mut self.ints;
        match bits_per_sample {
            8 => planar(bytes, channels, len, to, |[b]: [u8; 1]| i32::from(b) - 128),
            16 => planar(bytes, channels, len, to, |b: [u8; 2]| {
                i32::from(i16::from_le_bytes(b))
            }),
            24 => planar(bytes, channels, len, to, |[a, b, c]: [u8; 3]| {
                i32::from_le_bytes([0, a, b, c]) >> 8
            }),
            _ => planar(bytes, channels, len, to, |b: [u8; 4]| i32::from_le_bytes(b)),
        }
        Samples::Int(Block {
            sample_rate,
            bits_per_sample,
            channels: info.channels,
            len,
            samples: &self.ints,
        })
    }
}

/// Puts the interleaved samples in `bytes`, `len` for each of `channels`, in `out` planar.
fn planar<const BYTES: usize, T: Copy + Default>(
    bytes: &[u8],
    channels: usize,
    len: usize,
    out: &mut Vec<T>,
    sample: impl Fn([u8; BYTES]) -> T,
) {
    out.resize(channels * len, T::default());
    let (samples, _) = bytes.as_chunks::<BYTES>();
    for (channel, out) in out.chunks_exact_mut(len.max(1)).enumerate() {
        let from = samples.iter().skip(channel).step_by(channels);
        for (to, &bytes) in out.iter_mut().zip(from) {
            *to = sample(bytes);
        }
    }
}

/// The float a float file's integer stands for: floats of about the same size are integers close
/// together.
fn float(coded: u32) -> f32 {
    const LOW_EXPONENT: u32 = 0x3C00_0000;
    let bits = coded & !LOW_EXPONENT | !(coded & LOW_EXPONENT) ^ !LOW_EXPONENT;
    f32::from_bits(if bits >> 31 == 1 {
        !bits | 0x8000_0000
    } else {
        bits
    })
}

#[cfg(test)]
mod tests;
