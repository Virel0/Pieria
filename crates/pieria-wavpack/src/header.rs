//! The 32-byte header of every WavPack block and its flags, as the author's "WavPack 4 & 5
//! Binary File / Block Format" document gives them, and the standard sample rates its 4-bit
//! index names, observed (`docs/observations/wavpack-blocks.md`).

use pieria_core::Error;

/// A block header's size.
pub const HEADER: usize = 32;

/// The versions the document says decoders take.
const VERSIONS: std::ops::RangeInclusive<u16> = 0x402..=0x410;

/// The sample rates the flags' rate index names, observed from ffmpeg's encoder; index 15
/// leaves the rate to a sample-rate sub-block.
const RATES: [u32; 15] = [
    6000, 8000, 9600, 11025, 12000, 16000, 22050, 24000, 32000, 44100, 48000, 64000, 88200, 96000,
    192000,
];

/// The flags' bits (the document's section 2.0).
pub(crate) mod flag {
    /// Mono output.
    pub(crate) const MONO: u32 = 1 << 2;
    /// Hybrid (lossy) mode.
    pub(crate) const HYBRID: u32 = 1 << 3;
    /// Mid/side stereo.
    pub(crate) const JOINT: u32 = 1 << 4;
    /// Floating-point data.
    pub(crate) const FLOAT: u32 = 1 << 7;
    /// Hybrid mode's limits follow the bitrate and each channel's level.
    pub(crate) const HYBRID_BITRATE: u32 = 1 << 9;
    /// Hybrid mode's bitrate is balanced between the channels.
    pub(crate) const HYBRID_BALANCE: u32 = 1 << 10;
    /// The first block of a multichannel frame.
    pub(crate) const INITIAL: u32 = 1 << 11;
    /// The last block of a multichannel frame.
    pub(crate) const FINAL: u32 = 1 << 12;
    /// Hybrid noise shaping with a negative weight feeds back the total error.
    pub(crate) const IIR: u32 = 1 << 29;
    /// Mono data output as stereo.
    pub(crate) const FALSE_STEREO: u32 = 1 << 30;
    /// DSD audio.
    pub(crate) const DSD: u32 = 1 << 31;
}

/// A block's header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    /// The block's size in bytes, header included.
    pub size: usize,
    /// The format version.
    pub version: u16,
    /// The first sample's place in the file (40 bits).
    pub block_index: u64,
    /// The file's samples per channel, where the first block gives them; `None` if unknown.
    pub total_samples: Option<u64>,
    /// Samples per channel in the block; 0 for a block without audio.
    pub samples: u32,
    /// The flags.
    pub flags: u32,
    /// The checksum of the decoded samples.
    pub crc: u32,
}

impl Header {
    /// Reads the header `data` starts with.
    pub fn parse(data: &[u8]) -> Result<Self, Error> {
        let Some(head) = data.first_chunk::<HEADER>() else {
            return Err(Error::Truncated {
                at: data.len() as u64,
            });
        };
        if !head.starts_with(b"wvpk") {
            return Err(invalid("a WavPack block without its marker"));
        }
        let word = |at: usize| {
            head.get(at..at + 4)
                .and_then(|b| b.try_into().ok())
                .map_or(0, u32::from_le_bytes)
        };
        let byte = |at: usize| head.get(at).copied().unwrap_or(0);
        let version = u16::from_le_bytes([byte(8), byte(9)]);
        if !VERSIONS.contains(&version) {
            return Err(Error::Unsupported {
                at: 8,
                what: "a WavPack version outside 0x402 to 0x410",
            });
        }
        let total = word(12);
        let header = Self {
            size: word(4) as usize + 8,
            version,
            block_index: u64::from(byte(10)) << 32 | u64::from(word(16)),
            total_samples: (total != u32::MAX)
                .then(|| u64::from(byte(11)) << 32 | u64::from(total)),
            samples: word(20),
            flags: word(24),
            crc: word(28),
        };
        if header.size < HEADER {
            return Err(invalid("a WavPack block smaller than its header"));
        }
        Ok(header)
    }

    /// Bytes per sample: 1 to 4.
    pub fn bytes_per_sample(&self) -> u8 {
        (self.flags & 3) as u8 + 1
    }

    /// Whether the block holds one channel (mono, or mono shown as stereo).
    pub fn mono_data(&self) -> bool {
        self.flags & (flag::MONO | flag::FALSE_STEREO) != 0
    }

    /// Channels the block gives: 1 for mono, 2 for stereo and false stereo.
    pub fn channels(&self) -> u8 {
        if self.flags & flag::MONO != 0 { 1 } else { 2 }
    }

    /// Whether the samples are floating point.
    pub fn float(&self) -> bool {
        self.flags & flag::FLOAT != 0
    }

    /// The left shift applied after decoding.
    pub fn shift(&self) -> u32 {
        (self.flags >> 13) & 31
    }

    /// Whether this is the first, and the last, block of its frame.
    pub fn initial(&self) -> bool {
        self.flags & flag::INITIAL != 0
    }

    /// Whether this is the last block of its frame.
    pub fn last(&self) -> bool {
        self.flags & flag::FINAL != 0
    }

    /// The sample rate the flags name, or `None` where a sub-block gives it.
    pub fn sample_rate(&self) -> Option<u32> {
        RATES.get(((self.flags >> 23) & 15) as usize).copied()
    }
}

fn invalid(what: &'static str) -> Error {
    Error::Invalid { at: 0, what }
}

#[cfg(test)]
mod tests;
