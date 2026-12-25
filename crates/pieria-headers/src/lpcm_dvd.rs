//! The 3-byte header DVD puts before each packet's LPCM samples, after the number, frame count
//! and pointer its private streams start with. DVD's specification isn't free, so the header
//! was learned by observation: `docs/observations/program-stream.md` says what was observed and
//! how each field was confirmed.

use pieria_core::Error;

/// How long the header is.
pub const HEADER: usize = 3;

/// What a DVD LPCM header says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LpcmHeader {
    /// The channels it carries, 1 to 8.
    pub channels: u8,
    /// Samples per second: 48,000, 96,000, 44,100 or 32,000.
    pub sample_rate: u32,
    /// Bits per sample: 16, 20 or 24.
    pub bits: u8,
}

/// Reads the header `data` starts with.
pub fn parse_header(data: &[u8]) -> Result<LpcmHeader, Error> {
    let Some(&[_, format, _]) = data.first_chunk::<HEADER>() else {
        return Err(Error::Truncated {
            at: u64::try_from(data.len()).unwrap_or(u64::MAX),
        });
    };
    let bits = match format >> 6 {
        0 => 16,
        1 => 20,
        2 => 24,
        _ => {
            return Err(Error::Unsupported {
                at: 1,
                what: "a DVD LPCM depth code ffprobe doesn't read",
            });
        }
    };
    let sample_rate = match format >> 4 & 3 {
        0 => 48_000,
        1 => 96_000,
        2 => 44_100,
        _ => 32_000,
    };
    Ok(LpcmHeader {
        channels: (format & 7) + 1,
        sample_rate,
        bits,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The headers ffmpeg wrote for known audio, and those ffprobe was seen to read so.
    #[test]
    fn reads_the_headers_observed() {
        for (format, channels, sample_rate, bits) in [
            (0x00, 1, 48_000, 16),
            (0x01, 2, 48_000, 16),
            (0x11, 2, 96_000, 16),
            (0x21, 2, 44_100, 16),
            (0x31, 2, 32_000, 16),
            (0x41, 2, 48_000, 20),
            (0x85, 6, 48_000, 24),
            (0x07, 8, 48_000, 16),
        ] {
            assert_eq!(
                parse_header(&[0x0C, format, 0x80]),
                Ok(LpcmHeader {
                    channels,
                    sample_rate,
                    bits
                }),
                "{format:02x}"
            );
        }
    }

    #[test]
    fn refuses_what_ffprobe_does_not_read_and_a_header_cut_short() {
        assert!(matches!(
            parse_header(&[0x0C, 0xC1, 0x80]),
            Err(Error::Unsupported { .. })
        ));
        assert!(matches!(
            parse_header(&[0x0C, 0x01]),
            Err(Error::Truncated { at: 2 })
        ));
    }
}
