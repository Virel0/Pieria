//! The four-byte frame header (`docs/observations/mp3-layout.md`): sync, version, layer,
//! protection, bit rate, sample rate, padding, channel mode and mode extension.

use pieria_core::Error;

/// Bit rates in kbit/s by index: MPEG-1, then MPEG-2 and 2.5 (mp3-layout.md).
const BITRATES: [[u16; 15]; 2] = [
    [
        0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
    ],
    [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160],
];

/// Sample rates by index, MPEG-1's; MPEG-2 halves them and MPEG-2.5 quarters them.
const RATES: [u32; 3] = [44100, 48000, 32000];

/// Which MPEG audio version a frame is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Version {
    /// MPEG-1: two granules a frame, 32 to 48 kHz.
    Mpeg1,
    /// MPEG-2's lower sample rates: one granule a frame, 16 to 24 kHz.
    Mpeg2,
    /// MPEG-2.5: one granule a frame, 8 to 12 kHz.
    Mpeg25,
}

/// A Layer III frame header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    /// The MPEG version.
    pub version: Version,
    /// Whether a 16-bit CRC follows the header.
    pub crc: bool,
    /// The bit rate index, 1 to 14.
    pub bitrate_index: u8,
    /// The sample rate index, 0 to 2.
    pub rate_index: u8,
    /// Whether the frame has one byte of padding.
    pub padding: bool,
    /// The channel mode: 0 stereo, 1 joint stereo, 2 dual channel, 3 mono.
    pub mode: u8,
    /// The mode extension (joint stereo): bit 1 mid/side, bit 0 intensity.
    pub mode_extension: u8,
}

impl Header {
    /// Reads the header `data` starts with. Layers I and II, free format and the reserved
    /// values are refused.
    pub fn parse(data: &[u8]) -> Result<Self, Error> {
        let bytes: [u8; 4] =
            data.get(..4)
                .and_then(|b| b.try_into().ok())
                .ok_or(Error::Truncated {
                    at: data.len() as u64,
                })?;
        let word = u32::from_be_bytes(bytes);
        if word >> 21 != 0x7FF {
            return Err(invalid("a frame without its sync word"));
        }
        let version = match (word >> 19) & 3 {
            3 => Version::Mpeg1,
            2 => Version::Mpeg2,
            0 => Version::Mpeg25,
            _ => return Err(invalid("a frame of the reserved MPEG version")),
        };
        match (word >> 17) & 3 {
            1 => {}
            0 => return Err(invalid("a frame of the reserved layer")),
            _ => {
                return Err(Error::Unsupported {
                    at: 0,
                    what: "MPEG audio layers I and II",
                });
            }
        }
        let bitrate_index = ((word >> 12) & 15) as u8;
        if bitrate_index == 0 {
            return Err(Error::Unsupported {
                at: 0,
                what: "free format MP3",
            });
        }
        if bitrate_index == 15 {
            return Err(invalid("a frame of the reserved bit rate"));
        }
        let rate_index = ((word >> 10) & 3) as u8;
        if rate_index == 3 {
            return Err(invalid("a frame of the reserved sample rate"));
        }
        Ok(Self {
            version,
            crc: (word >> 16) & 1 == 0,
            bitrate_index,
            rate_index,
            padding: (word >> 9) & 1 == 1,
            mode: ((word >> 6) & 3) as u8,
            mode_extension: ((word >> 4) & 3) as u8,
        })
    }

    /// Whether the frame has MPEG-2's or 2.5's lower sample frequencies (one granule).
    pub fn lsf(&self) -> bool {
        self.version != Version::Mpeg1
    }

    /// Samples per second.
    pub fn sample_rate(&self) -> u32 {
        let base = RATES
            .get(usize::from(self.rate_index))
            .copied()
            .unwrap_or(44100);
        match self.version {
            Version::Mpeg1 => base,
            Version::Mpeg2 => base / 2,
            Version::Mpeg25 => base / 4,
        }
    }

    /// The bit rate in bits per second.
    pub fn bitrate(&self) -> u32 {
        let table = BITRATES.get(usize::from(self.lsf()));
        let kbps = table
            .and_then(|t| t.get(usize::from(self.bitrate_index)))
            .copied();
        u32::from(kbps.unwrap_or(0)) * 1000
    }

    /// The frame's length in bytes, header included.
    pub fn frame_length(&self) -> usize {
        let per = if self.lsf() { 72 } else { 144 };
        (per * self.bitrate() / self.sample_rate()) as usize + usize::from(self.padding)
    }

    /// Channels: 1 for mono, else 2.
    pub fn channels(&self) -> usize {
        if self.mode == 3 { 1 } else { 2 }
    }

    /// Granules a frame: 2 for MPEG-1, 1 otherwise.
    pub fn granules(&self) -> usize {
        if self.lsf() { 1 } else { 2 }
    }

    /// Samples per channel a frame decodes to.
    pub fn samples(&self) -> usize {
        576 * self.granules()
    }

    /// The side information's length in bytes.
    pub fn side_length(&self) -> usize {
        match (self.lsf(), self.channels()) {
            (false, 1) => 17,
            (false, _) => 32,
            (true, 1) => 9,
            (true, _) => 17,
        }
    }

    /// Where the side information starts: after the header and any CRC.
    pub fn side_start(&self) -> usize {
        if self.crc { 6 } else { 4 }
    }

    /// The sample rate's place in the measured tables: 44.1, 48, 32, 22.05, 24, 16, 11.025,
    /// 12 and 8 kHz.
    pub(crate) fn rate_table(&self) -> usize {
        let version = match self.version {
            Version::Mpeg1 => 0,
            Version::Mpeg2 => 1,
            Version::Mpeg25 => 2,
        };
        version * 3 + usize::from(self.rate_index)
    }
}

fn invalid(what: &'static str) -> Error {
    Error::Invalid { at: 0, what }
}

#[cfg(test)]
mod tests;
