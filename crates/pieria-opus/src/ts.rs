//! Opus in MPEG transport streams, as the Opus mapping for them published at opus-codec.org
//! (`ETSI_TS_opus-v0.1.3-draft`) lays it out: each access unit, one Opus packet of every stream
//! of the track, comes after a control header that gives its size and may carry trims, and the
//! stream's extension descriptor gives its channels by a code.

use pieria_core::Error;
use pieria_headers::opus::{ChannelMapping, OpusConfig};

/// The tag of the extension descriptor (ETSI EN 300 468) under which the Opus audio descriptor
/// sits, and that descriptor's extension tag.
pub const DESCRIPTOR_TAG: (u8, u8) = (0x7F, 0x80);

/// An access unit's place in the data its control header starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessUnit {
    /// Where the Opus packet lies, after the header.
    pub packet: std::ops::Range<usize>,
    /// Samples at 48 kHz the header says to drop from the start of the packet's audio.
    pub start_trim: Option<u16>,
    /// Samples at 48 kHz the header says to drop from its end.
    pub end_trim: Option<u16>,
}

impl AccessUnit {
    /// Reads the control header `data` starts with: its 11-bit prefix of ones, three flags,
    /// the access unit's size as a run of bytes that add up (255 meaning more follow), the trims
    /// its flags announce, and any extension, which is read past. Data that doesn't start with
    /// the prefix is invalid; a header or packet that runs past the data is truncated.
    pub fn parse(data: &[u8]) -> Result<Self, Error> {
        let truncated = || Error::Truncated {
            at: data.len() as u64,
        };
        let &[a, b, ..] = data else {
            return Err(truncated());
        };
        if (u16::from_be_bytes([a, b]) >> 5) != 0x3FF {
            return Err(Error::Invalid {
                at: 0,
                what: "an Opus access unit without its control header's prefix",
            });
        }
        let mut at = 2;
        let mut size = 0usize;
        loop {
            let byte = *data.get(at).ok_or_else(truncated)?;
            at += 1;
            size += usize::from(byte);
            if byte != 0xFF {
                break;
            }
        }
        let mut trim = |present: bool| -> Result<Option<u16>, Error> {
            if !present {
                return Ok(None);
            }
            let bytes = data.get(at..at + 2).ok_or_else(truncated)?;
            at += 2;
            let value = bytes.iter().fold(0u16, |v, &x| (v << 8) | u16::from(x));
            Ok(Some(value & 0x1FFF))
        };
        let start_trim = trim(b & 0x10 != 0)?;
        let end_trim = trim(b & 0x08 != 0)?;
        if b & 0x04 != 0 {
            let length = *data.get(at).ok_or_else(truncated)?;
            at += 1 + usize::from(length);
        }
        let end = at + size;
        if end > data.len() {
            return Err(truncated());
        }
        Ok(Self {
            packet: at..end,
            start_trim,
            end_trim,
        })
    }

    /// The bytes the access unit takes, header and packet.
    pub fn len(&self) -> usize {
        self.packet.end
    }

    /// Whether the access unit is its header alone, with no packet.
    pub fn is_empty(&self) -> bool {
        self.packet.is_empty()
    }
}

/// The track a channel configuration code describes: codes 1 to 8 are that many channels,
/// one or two as mapping family 0 and three to eight in Vorbis's order as family 1, with the
/// mapping's table of streams. Code 7 (6.1), whose table ffmpeg couldn't be made to write, and
/// every other code are unsupported. A transport stream carries no pre-skip or output gain, so
/// both are 0.
pub fn config(code: u8) -> Result<OpusConfig, Error> {
    let (streams, coupled, map): (u8, u8, &[u8]) = match code {
        1 => (1, 0, &[0]),
        2 => (1, 1, &[0, 1]),
        3 => (2, 1, &[0, 2, 1]),
        4 => (2, 2, &[0, 1, 2, 3]),
        5 => (3, 2, &[0, 4, 1, 2, 3]),
        6 => (4, 2, &[0, 4, 1, 2, 3, 5]),
        8 => (5, 3, &[0, 6, 1, 2, 3, 4, 5, 7]),
        _ => {
            return Err(Error::Unsupported {
                at: 0,
                what: "an Opus channel configuration code in a transport stream other than 1 to 6 and 8",
            });
        }
    };
    let family = u8::from(code > 2);
    Ok(OpusConfig {
        channels: code,
        pre_skip: 0,
        input_sample_rate: 0,
        output_gain: 0,
        mapping_family: family,
        mapping: (family == 1).then(|| ChannelMapping {
            streams,
            coupled,
            map: map.to_vec(),
        }),
    })
}

#[cfg(test)]
mod tests;
