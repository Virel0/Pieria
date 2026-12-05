//! The ADTS header ffmpeg's muxer puts before each AAC frame in a transport stream, made from
//! the stream's AudioSpecificConfig. Its layout is the one `pieria_headers::aac` reads, learned
//! by observation (`docs/observations/aac-setup-data.md`); the values ffmpeg writes in the
//! fields that reader doesn't interpret were observed too (`docs/observations/ts-writing.md`).

use pieria_core::Error;
use pieria_headers::aac;

/// An ADTS header's size, without a CRC.
pub(super) const SIZE: usize = 7;
/// The largest frame length the header's 13 bits hold.
const MAX_FRAME: usize = (1 << 13) - 1;

/// What every ADTS header of a stream shares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Header {
    /// The object type less 1: AAC LC's 2 is written 1.
    profile: u8,
    rate_index: u8,
    channel_configuration: u8,
}

impl Header {
    /// From an AudioSpecificConfig. HE-AAC's give their core's object type and rate, as
    /// ffmpeg writes them. Object types above 4 and channel configurations of 0 (a program
    /// configuration) or above 7 have no ADTS form here.
    pub fn new(config: &[u8]) -> Result<Self, Error> {
        let c = aac::parse_audio_specific_config(config)?;
        let rate_index = aac::SAMPLE_RATES
            .iter()
            .position(|&r| r == c.sample_rate)
            .and_then(|i| u8::try_from(i).ok());
        match (c.object_type, c.channel_configuration, rate_index) {
            (1..=4, 1..=7, Some(rate_index)) => Ok(Self {
                profile: c.object_type - 1,
                rate_index,
                channel_configuration: c.channel_configuration,
            }),
            _ => Err(Error::Unsupported {
                at: 0,
                what: "an AAC configuration an ADTS header can't describe",
            }),
        }
    }

    /// The header for a frame of `raw` bytes: the sync word, MPEG-4, no CRC, the stream's
    /// profile, rate and channels, the frame's length with the header, a buffer fullness of
    /// 0x7FF (variable rate) and one raw data block.
    pub fn for_frame(&self, raw: usize) -> Result<[u8; SIZE], Error> {
        let length =
            raw.checked_add(SIZE)
                .filter(|&n| n <= MAX_FRAME)
                .ok_or(Error::Unsupported {
                    at: 0,
                    what: "an AAC frame too long for an ADTS header",
                })?;
        let length = u16::try_from(length).unwrap_or(0);
        let [len_hi, len_lo] = length.to_be_bytes();
        Ok([
            0xFF,
            0xF1,
            (self.profile << 6) | (self.rate_index << 2) | (self.channel_configuration >> 2),
            ((self.channel_configuration & 0x03) << 6) | (len_hi >> 3),
            (len_hi << 5) | (len_lo >> 3),
            ((len_lo & 0x07) << 5) | 0x1F,
            0xFC,
        ])
    }
}

#[cfg(test)]
mod tests;
