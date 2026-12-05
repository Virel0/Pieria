//! Decoding whole frames (RFC 9639, 9): the header, a subframe per channel, the stereo coding
//! undone, and the CRC-16 of the footer.

pub use pieria_core::audio::Block;
use pieria_core::{Error, Limits};
use pieria_headers::flac::StreamInfo;

use crate::bits::Bits;
use crate::crc::crc16;
use crate::header::{FrameHeader, Stereo, parse_header};
use crate::predict::Range;
use crate::stereo;
use crate::subframe::{finish, finish_pair, read_subframe};

/// Decodes FLAC frames one at a time, reusing its buffers from frame to frame. Frames come from
/// a FLAC file or a container: a Matroska block or an MP4 sample holds exactly one.
///
/// Each frame decodes to a [`Block`] of 1 to 8 channels of 4 to 32 bits, in FLAC's order (RFC
/// 9639, 9.1.3): left and right for stereo, and for 5.1 front left, front right, front center,
/// LFE, back left, back right.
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
        let mut pending = [None; 8];
        // A 32-bit stereo frame's side channel takes 33 bits, so it's held apart, as `i64`s.
        let wide = |index| header.stereo.is_side(index) && bits == 32;
        let subframes = match header.stereo {
            Stereo::Independent(_) => &mut self.samples,
            _ => {
                self.work.resize(total, 0);
                &mut self.work
            }
        };
        // Every subframe's bits are read, then their predictions worked out, two at a time.
        for (index, (out, p)) in subframes.chunks_exact_mut(n).zip(&mut pending).enumerate() {
            let bits = u32::from(bits) + u32::from(header.stereo.is_side(index));
            *p = Some(
                if wide(index) {
                    self.wide.resize(n, 0);
                    read_subframe(&mut r, &mut self.wide, bits)
                } else {
                    read_subframe(&mut r, out, bits)
                }
                .map_err(at)?,
            );
        }
        let mut channels = subframes.chunks_exact_mut(n).zip(pending.iter().flatten());
        let mut index = 0;
        while let Some((a, pa)) = channels.next() {
            match channels.next() {
                Some((b, pb)) if !wide(index) && !wide(index + 1) => finish_pair(a, pa, b, pb),
                Some((b, pb)) if wide(index) => {
                    finish(&mut self.wide, pa).and_then(|()| finish(b, pb))
                }
                Some((_, pb)) => finish(a, pa).and_then(|()| finish(&mut self.wide, pb)),
                None => finish(a, pa),
            }
            .map_err(at)?;
            index += 2;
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

    /// Trades the buffer the last decoded block's samples are in for `other`, so the block's
    /// samples can be kept without a copy; the next frame decodes into what was `other`.
    pub(crate) fn swap_samples(&mut self, other: &mut Vec<i32>) {
        std::mem::swap(&mut self.samples, other);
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

#[cfg(test)]
mod tests;
