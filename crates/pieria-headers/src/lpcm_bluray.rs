//! The 4-byte header Blu-ray puts before each PES packet's LPCM samples. Its layout comes from
//! the Blu-ray Disc Association's specification, which isn't free, so it was learned by
//! observation: `docs/observations/bluray-lpcm.md` says what was observed and how each field
//! was confirmed. Codes not observed are refused.

use crate::invalid;
use pieria_core::Error;

/// What a Blu-ray LPCM header says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LpcmHeader {
    /// How many bytes of samples follow the header in the packet.
    pub size: u16,
    /// The channel code as written (byte 2's high 4 bits).
    pub channel_code: u8,
    /// The channels it carries. Odd counts are stored padded to the next even one.
    pub channels: u8,
    /// Samples per second.
    pub sample_rate: u32,
    /// Bits per sample: 16 or 24, stored in 2 or 3 bytes.
    pub bits: u8,
}

impl LpcmHeader {
    /// The bytes one sample of every stored channel takes, padding included.
    pub fn frame_bytes(&self) -> usize {
        usize::from(self.channels + self.channels % 2) * if self.bits == 16 { 2 } else { 3 }
    }
}

/// The channel codes observed, with the channels each carried.
const CHANNELS: [(u8, u8); 9] = [
    (1, 1),
    (3, 2),
    (4, 3),
    (6, 4),
    (7, 4),
    (8, 5),
    (9, 6),
    (10, 7),
    (11, 8),
];

/// Reads the header `data` starts with.
pub fn parse_header(data: &[u8]) -> Result<LpcmHeader, Error> {
    let Some(&[s0, s1, layout, depth]) = data.first_chunk::<4>() else {
        return Err(Error::Truncated {
            at: u64::try_from(data.len()).unwrap_or(u64::MAX),
        });
    };
    let channel_code = layout >> 4;
    let channels = CHANNELS
        .iter()
        .find(|(code, _)| *code == channel_code)
        .map(|&(_, n)| n)
        .ok_or(unsupported("a Blu-ray LPCM channel code not observed"))?;
    let sample_rate = match layout & 0x0F {
        1 => 48_000,
        4 => 96_000,
        5 => 192_000,
        _ => return Err(unsupported("a Blu-ray LPCM rate code not observed")),
    };
    let bits = match depth {
        0x40 => 16,
        0xC0 => 24,
        _ => return Err(unsupported("a Blu-ray LPCM depth byte not observed")),
    };
    let header = LpcmHeader {
        size: u16::from_be_bytes([s0, s1]),
        channel_code,
        channels,
        sample_rate,
        bits,
    };
    if usize::from(header.size) % header.frame_bytes() != 0 {
        return Err(invalid("a Blu-ray LPCM size that isn't whole samples"));
    }
    Ok(header)
}

fn unsupported(what: &'static str) -> Error {
    Error::Unsupported { at: 2, what }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_headers_observed() {
        // 5.1, 48 kHz, 16 bits: 240 samples of 6 channels, 2 bytes each.
        let h = parse_header(&[0x0B, 0x40, 0x91, 0x40]).unwrap();
        assert_eq!(
            (h.size, h.channels, h.sample_rate, h.bits),
            (2880, 6, 48_000, 16)
        );
        // Mono, 96 kHz, 24 bits, stored as two channels: 360 samples of 6 bytes.
        let h = parse_header(&[0x08, 0x70, 0x14, 0xC0]).unwrap();
        assert_eq!(
            (h.channels, h.sample_rate, h.bits, h.frame_bytes()),
            (1, 96_000, 24, 6)
        );
        // 7.1 at 192 kHz.
        let h = parse_header(&[0x0F, 0x00, 0xB5, 0x40]).unwrap();
        assert_eq!((h.channels, h.sample_rate), (8, 192_000));
    }

    #[test]
    fn refuses_codes_not_observed() {
        for header in [
            [0x03, 0xC0, 0x21, 0x40], // channel code 2
            [0x03, 0xC0, 0x12, 0x40], // rate code 2
            [0x03, 0xC0, 0x11, 0x80], // depth code 2 (20 bits?)
            [0x03, 0xC0, 0x11, 0x41], // low bits set
        ] {
            assert!(
                matches!(parse_header(&header), Err(Error::Unsupported { .. })),
                "{header:02x?}"
            );
        }
        assert!(
            parse_header(&[0x03, 0xC1, 0x11, 0x40]).is_err(),
            "part of a sample"
        );
        assert!(parse_header(&[0x03, 0xC0, 0x11]).is_err(), "cut short");
    }
}
