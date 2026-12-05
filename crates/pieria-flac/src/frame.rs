//! Decoding whole frames (RFC 9639, 9): the header, a subframe per channel, the stereo coding
//! undone, and the CRC-16 of the footer; and [`Block`], the audio a frame decodes to.

use pieria_core::{Error, Limits};
use pieria_headers::flac::StreamInfo;

use crate::bits::Bits;
use crate::crc::crc16;
use crate::header::{FrameHeader, Stereo, parse_header};
use crate::md5::Md5;
use crate::predict::Range;
use crate::stereo;
use crate::subframe::decode_subframe;

/// Decodes FLAC frames one at a time, reusing its buffers from frame to frame. Frames come from
/// a FLAC file or a container: a Matroska block or an MP4 sample holds exactly one.
#[derive(Debug, Clone)]
pub struct FrameDecoder {
    info: Option<StreamInfo>,
    limits: Limits,
    /// A stereo frame's two subframes, `block_size` samples apiece, before the stereo coding is
    /// undone.
    work: Vec<i32>,
    /// A side channel of 33 bits, for 32-bit stereo.
    wide: Vec<i64>,
    /// The decoded block, planar.
    samples: Vec<i32>,
}

/// The audio of one frame: `len` samples for each channel, planar, as signed integers of
/// `bits_per_sample` bits. Channels are in FLAC's order (RFC 9639, 9.1.3): left and right for
/// stereo, and for 5.1 front left, front right, front center, LFE, back left, back right.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Block<'a> {
    /// Samples per second, from the frame or the stream's STREAMINFO; 0 for content that isn't
    /// audio.
    pub sample_rate: u32,
    /// Bits per sample, 4 to 32: every sample lies from −2^(bits − 1) to 2^(bits − 1) − 1.
    pub bits_per_sample: u8,
    /// How many channels, 1 to 8.
    pub channels: u8,
    /// Samples per channel.
    pub len: usize,
    samples: &'a [i32],
}

impl FrameDecoder {
    /// A decoder for frames of the stream `info` describes, if known: a frame may leave its
    /// sample rate and bit depth to STREAMINFO, and can't be decoded without it then. Within
    /// `limits`.
    pub fn new(info: Option<StreamInfo>, limits: Limits) -> Self {
        Self {
            info,
            limits,
            work: Vec::new(),
            wide: Vec::new(),
            samples: Vec::new(),
        }
    }

    /// Decodes the frame `data` starts with, checking both its CRCs, and says how many bytes it
    /// took. Running out of data is [`Error::Truncated`]; the error's place counts from the start
    /// of `data`.
    pub fn decode(&mut self, data: &[u8]) -> Result<(Block<'_>, usize), Error> {
        let header = parse_header(data)?;
        let (sample_rate, bits) = self.rate_and_depth(&header)?;
        let channels = usize::from(header.stereo.channels());
        let n = header.block_size as usize;
        let total = channels * n;
        self.limits.allocation(
            total as u64 * 8 + n as u64 * 8,
            u64::try_from(header.len).unwrap_or(0),
        )?;
        self.samples.resize(total, 0);
        let body = data.get(header.len..).unwrap_or_default();
        let mut r = Bits::new(body);
        let at = |e| shifted(e, header.len);
        if let Stereo::Independent(_) = header.stereo {
            for out in self.samples.chunks_exact_mut(n) {
                decode_subframe(&mut r, out, u32::from(bits)).map_err(at)?;
            }
        } else {
            self.work.resize(total, 0);
            for (index, out) in self.work.chunks_exact_mut(n).enumerate() {
                if !header.stereo.is_side(index) {
                    decode_subframe(&mut r, out, u32::from(bits)).map_err(at)?;
                } else if bits < 32 {
                    decode_subframe(&mut r, out, u32::from(bits) + 1).map_err(at)?;
                } else {
                    self.wide.resize(n, 0);
                    decode_subframe(&mut r, &mut self.wide, 33).map_err(at)?;
                }
            }
        }
        r.align();
        let end = header.len + r.bytes_read();
        let footer = data.get(end..end + 2).ok_or(Error::Truncated {
            at: u64::try_from(data.len()).unwrap_or(u64::MAX),
        })?;
        let at = u64::try_from(end).unwrap_or(u64::MAX);
        let stored = u16::from_be_bytes(footer.try_into().unwrap_or([0; 2]));
        if crc16(data.get(..end).unwrap_or_default()) != stored {
            return Err(Error::Invalid {
                at,
                what: "a frame whose CRC doesn't match",
            });
        }
        let (left, right) = self.samples.split_at_mut(n);
        let (first, second) = self.work.split_at(n.min(self.work.len()));
        let range = Range::new(u32::from(bits), at);
        match (header.stereo, bits) {
            (Stereo::Independent(_), _) => {}
            (Stereo::SideRight, 32) => {
                stereo::restore(header.stereo, &self.wide, second, left, right, range)?
            }
            (_, 32) => stereo::restore(header.stereo, first, &self.wide, left, right, range)?,
            _ => stereo::restore(header.stereo, first, second, left, right, range)?,
        }
        let block = Block {
            sample_rate,
            bits_per_sample: bits,
            channels: header.stereo.channels(),
            len: n,
            samples: &self.samples,
        };
        Ok((block, end + 2))
    }

    /// The frame's sample rate and bit depth, from its header or else STREAMINFO.
    fn rate_and_depth(&self, header: &FrameHeader) -> Result<(u32, u8), Error> {
        let missing = Error::Invalid {
            at: 2,
            what: "a frame that refers to a STREAMINFO not given",
        };
        let rate = match header.sample_rate {
            Some(rate) => rate,
            None => self.info.ok_or(missing.clone())?.sample_rate,
        };
        let bits = match header.bits_per_sample {
            Some(bits) => bits,
            None => self.info.ok_or(missing)?.bits_per_sample,
        };
        if !(4..=32).contains(&bits) {
            return Err(Error::Invalid {
                at: 3,
                what: "a bit depth outside 4 to 32",
            });
        }
        Ok((rate, bits))
    }
}

/// `e` with its place moved on by `by` bytes.
pub(crate) fn shifted(e: Error, by: usize) -> Error {
    let by = u64::try_from(by).unwrap_or(u64::MAX);
    match e {
        Error::Truncated { at } => Error::Truncated {
            at: at.saturating_add(by),
        },
        Error::Invalid { at, what } => Error::Invalid {
            at: at.saturating_add(by),
            what,
        },
        Error::Unsupported { at, what } => Error::Unsupported {
            at: at.saturating_add(by),
            what,
        },
        Error::TooLarge { at, limit } => Error::TooLarge {
            at: at.saturating_add(by),
            limit,
        },
        Error::Read { at, kind } => Error::Read {
            at: at.saturating_add(by),
            kind,
        },
        other => other,
    }
}

impl<'a> Block<'a> {
    /// Channel `index`'s samples.
    pub fn channel(&self, index: usize) -> Option<&'a [i32]> {
        let start = index.checked_mul(self.len)?;
        self.samples.get(start..start.checked_add(self.len)?)
    }

    /// Channel `index`'s samples as numbers from −1 to just under 1, for analysis such as
    /// loudness. 32-bit samples lose their lowest bits to `f32`'s precision.
    pub fn channel_f32(&self, index: usize) -> Option<impl Iterator<Item = f32> + 'a> {
        let scale = (1.0 / f64::from(1u32 << (self.bits_per_sample - 1))) as f32;
        Some(self.channel(index)?.iter().map(move |&s| s as f32 * scale))
    }

    /// Appends the block's samples to `out`, interleaved: the first sample of every channel, then
    /// the second, and so on.
    pub fn interleave(&self, out: &mut Vec<i32>) {
        let channels = usize::from(self.channels);
        let start = out.len();
        out.resize(start + self.len * channels, 0);
        let to = out.get_mut(start..).unwrap_or_default();
        for c in 0..channels {
            let from = self.channel(c).unwrap_or_default();
            let slots = to.iter_mut().skip(c).step_by(channels);
            for (slot, &s) in slots.zip(from) {
                *slot = s;
            }
        }
    }

    /// Adds the block to `md5` as RFC 9639, 8.2 says STREAMINFO's checksum covers it: samples
    /// interleaved, little-endian, each in as many whole bytes as its bit depth needs.
    pub fn update_md5(&self, md5: &mut Md5) {
        let width = usize::from(self.bits_per_sample).div_ceil(8);
        let channels = usize::from(self.channels);
        let mut bytes = [0u8; 4096];
        let mut held = 0;
        for i in 0..self.len {
            for c in 0..channels {
                let s = self.samples.get(c * self.len + i).copied().unwrap_or(0);
                let le = s.to_le_bytes();
                if let (Some(to), Some(from)) = (bytes.get_mut(held..held + width), le.get(..width))
                {
                    to.copy_from_slice(from);
                }
                held += width;
                if held + 4 > bytes.len() {
                    md5.update(bytes.get(..held).unwrap_or_default());
                    held = 0;
                }
            }
        }
        md5.update(bytes.get(..held).unwrap_or_default());
    }
}

#[cfg(test)]
mod tests;
