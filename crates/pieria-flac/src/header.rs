//! The frame header (RFC 9639, 9.1): sync code, blocking strategy, block size, sample rate,
//! channels and stereo coding, bit depth, the coded frame or sample number, and the CRC-8 that
//! ends it.

use pieria_core::Error;

use crate::crc::crc8;

/// How a frame's channels are coded (RFC 9639, 9.1.3 and 4.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stereo {
    /// Every channel coded on its own; this many channels, 1 to 8.
    Independent(u8),
    /// Left, then side (left minus right).
    LeftSide,
    /// Side, then right.
    SideRight,
    /// Mid (left plus right, halved), then side.
    MidSide,
}

impl Stereo {
    /// How many channels the frame holds.
    pub(crate) fn channels(self) -> u8 {
        match self {
            Self::Independent(n) => n,
            _ => 2,
        }
    }

    /// Whether channel `index` is a side channel, which takes one more bit per sample.
    pub(crate) fn is_side(self, index: usize) -> bool {
        matches!(
            (self, index),
            (Self::LeftSide, 1) | (Self::SideRight, 0) | (Self::MidSide, 1)
        )
    }
}

/// What a frame header says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FrameHeader {
    /// Whether the stream has a variable block size, so `number` counts samples, not frames.
    pub(crate) variable: bool,
    /// Samples per channel in the frame, 1 to 65535.
    pub(crate) block_size: u32,
    /// Samples per second, or None where the frame leaves it to STREAMINFO.
    pub(crate) sample_rate: Option<u32>,
    /// The channels and their coding.
    pub(crate) stereo: Stereo,
    /// Bits per sample, or None where the frame leaves it to STREAMINFO.
    pub(crate) bits_per_sample: Option<u8>,
    /// The frame's number, or its first sample's in a variable block size stream.
    pub(crate) number: u64,
    /// The header's length in bytes, its CRC included.
    pub(crate) len: usize,
}

/// Sample rates by their 4-bit code; 0, 12 to 14 and 15 are read elsewhere or forbidden.
const SAMPLE_RATES: [u32; 12] = [
    0, 88_200, 176_400, 192_000, 8_000, 16_000, 22_050, 24_000, 32_000, 44_100, 48_000, 96_000,
];

/// Bit depths by their 3-bit code; 0 is STREAMINFO's and 3 is reserved.
const BIT_DEPTHS: [u8; 8] = [0, 8, 12, 0, 16, 20, 24, 32];

/// Reads the frame header `data` starts with, checking its CRC-8.
pub(crate) fn parse_header(data: &[u8]) -> Result<FrameHeader, Error> {
    let &[b0, b1, b2, b3, ..] = data else {
        return Err(truncated(data));
    };
    if b0 != 0xFF || b1 & 0xFE != 0xF8 {
        return Err(invalid(0, "no frame sync code"));
    }
    let variable = b1 & 1 == 1;
    let (size_code, rate_code) = (b2 >> 4, b2 & 0x0F);
    let (stereo, bits_per_sample) = channels_and_depth(b3)?;
    if size_code == 0 {
        return Err(unsupported(2, "a reserved block size code"));
    }
    if rate_code == 15 {
        return Err(invalid(2, "the forbidden sample rate code"));
    }
    let (number, mut at) = coded_number(data, variable)?;
    let mut next = |n: usize| {
        let bytes = data.get(at..at + n).ok_or(truncated(data))?;
        at += n;
        Ok::<u32, Error>(bytes.iter().fold(0, |v, &b| (v << 8) | u32::from(b)))
    };
    let block_size = match size_code {
        1 => 192,
        2..=5 => 144 << size_code,
        6 => next(1)? + 1,
        7 => match next(2)? {
            0xFFFF => return Err(invalid(4, "the forbidden block size 65536")),
            v => v + 1,
        },
        _ => 1 << size_code,
    };
    let sample_rate = match rate_code {
        0 => None,
        12 => Some(next(1)? * 1000),
        13 => Some(next(2)?),
        14 => Some(next(2)? * 10),
        _ => SAMPLE_RATES.get(usize::from(rate_code)).copied(),
    };
    let crc = *data.get(at).ok_or(truncated(data))?;
    if crc8(data.get(..at).unwrap_or_default()) != crc {
        return Err(invalid(
            u64::try_from(at).unwrap_or(0),
            "a frame header whose CRC doesn't match",
        ));
    }
    Ok(FrameHeader {
        variable,
        block_size,
        sample_rate,
        stereo,
        bits_per_sample,
        number,
        len: at + 1,
    })
}

/// The channels, stereo coding and bit depth from the header's fourth byte, whose last bit is
/// reserved.
fn channels_and_depth(b3: u8) -> Result<(Stereo, Option<u8>), Error> {
    let (channel_code, depth_code) = (b3 >> 4, (b3 >> 1) & 0x07);
    let stereo = match channel_code {
        0..=7 => Stereo::Independent(channel_code + 1),
        8 => Stereo::LeftSide,
        9 => Stereo::SideRight,
        10 => Stereo::MidSide,
        _ => return Err(unsupported(3, "a reserved channel code")),
    };
    if depth_code == 3 {
        return Err(unsupported(3, "a reserved bit depth code"));
    }
    if b3 & 1 != 0 {
        return Err(unsupported(3, "a frame header's reserved bit set"));
    }
    let depth = BIT_DEPTHS
        .get(usize::from(depth_code))
        .copied()
        .unwrap_or(0);
    Ok((stereo, (depth != 0).then_some(depth)))
}

/// The frame or sample number from byte 4 on, coded like UTF-8 extended to 36 bits (RFC 9639,
/// 9.1.5), and where the header goes on after it. A frame number takes at most 6 bytes.
fn coded_number(data: &[u8], variable: bool) -> Result<(u64, usize), Error> {
    let first = *data.get(4).ok_or(truncated(data))?;
    let len = match first.leading_ones() {
        0 => 1,
        1 | 8 => return Err(invalid(4, "a coded number that doesn't start like UTF-8")),
        n => n as usize,
    };
    if !variable && len > 6 {
        return Err(invalid(4, "a frame number larger than 31 bits"));
    }
    // The first byte keeps the bits after its length prefix and the zero ending it.
    let mask = if len == 1 { 0x7F } else { 0xFF >> (len + 1) };
    let mut value = u64::from(first) & mask;
    let rest = data.get(5..4 + len).ok_or(truncated(data))?;
    for &byte in rest {
        if byte & 0xC0 != 0x80 {
            return Err(invalid(4, "a coded number with a bad continuation byte"));
        }
        value = (value << 6) | u64::from(byte & 0x3F);
    }
    Ok((value, 4 + len))
}

fn truncated(data: &[u8]) -> Error {
    Error::Truncated {
        at: u64::try_from(data.len()).unwrap_or(u64::MAX),
    }
}

fn invalid(at: u64, what: &'static str) -> Error {
    Error::Invalid { at, what }
}

fn unsupported(at: u64, what: &'static str) -> Error {
    Error::Unsupported { at, what }
}

#[cfg(test)]
mod tests;
