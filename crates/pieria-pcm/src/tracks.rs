//! PCM carried in other containers, frame by frame as their readers hand it out: the encoding of
//! a Matroska or QuickTime PCM track, for a [`Decoder`], and Blu-ray's LPCM packets, which carry
//! a header of their own.

use pieria_core::audio::Block;
use pieria_core::{Error, Limits};
use pieria_headers::lpcm_bluray;

use crate::format::Encoding;
use crate::samples::{Audio, Decoder};

/// The encoding of a Matroska PCM track, from its codec ID and bit depth (the Matroska codec
/// specifications): `A_PCM/INT/LIT` little-endian integers, 8-bit ones unsigned as in WAV
/// (observed, `docs/observations/pcm-in-containers.md`); `A_PCM/INT/BIG` big-endian integers,
/// 8-bit ones left out as no writer was seen to make them; `A_PCM/FLOAT/IEEE` little-endian
/// floats of 32 or 64 bits. `None` for other codecs and depths.
pub fn matroska(codec_id: &str, bit_depth: u64) -> Option<Encoding> {
    let bytes = u8::try_from(bit_depth / 8).ok()?;
    match (codec_id, bit_depth) {
        ("A_PCM/INT/LIT", 8) => Some(Encoding::Unsigned8),
        ("A_PCM/INT/LIT", 16 | 24 | 32) => Some(Encoding::Signed {
            bytes,
            big_endian: false,
        }),
        ("A_PCM/INT/BIG", 16 | 24 | 32) => Some(Encoding::Signed {
            bytes,
            big_endian: true,
        }),
        ("A_PCM/FLOAT/IEEE", 32 | 64) => Some(Encoding::Float {
            bytes,
            big_endian: false,
        }),
        _ => None,
    }
}

/// The encoding of a QuickTime sound description's PCM, from its format, its sample size and its
/// `enda` atom's flag (Apple's QuickTime File Format, sound sample descriptions): `raw ` 8-bit
/// unsigned; `twos` big-endian and `sowt` little-endian integers of the sample size; `in24`,
/// `in32`, `fl32` and `fl64` of the format's size, big-endian unless `enda` says little.
/// `None` for other formats, `lpcm` among them, whose layout is in flags not given here.
pub fn quicktime(format: [u8; 4], sample_size: u16, little_endian: bool) -> Option<Encoding> {
    let int = |bytes, big_endian| Some(Encoding::Signed { bytes, big_endian });
    let float = |bytes| {
        Some(Encoding::Float {
            bytes,
            big_endian: !little_endian,
        })
    };
    let bytes = match sample_size {
        8 | 16 | 24 | 32 => u8::try_from(sample_size / 8).ok()?,
        _ => 0,
    };
    match (&format, bytes) {
        (b"raw ", 1) => Some(Encoding::Unsigned8),
        (b"twos", 1..) => int(bytes, true),
        (b"sowt", 1..) => int(bytes, false),
        (b"in24", _) => int(3, !little_endian),
        (b"in32", _) => int(4, !little_endian),
        (b"fl32", _) => float(4),
        (b"fl64", _) => float(8),
        _ => None,
    }
}

/// Decodes Blu-ray LPCM packets: each PES packet's data, a 4-byte header
/// (`pieria_headers::lpcm_bluray`) then big-endian samples of 16 or 24 bits, an odd number of
/// channels stored with one more, last, that is left out (observed,
/// `docs/observations/pcm-in-containers.md`). Channels come in the stored order; their speakers
/// aren't given, as only their counts were observed.
#[derive(Debug, Clone)]
pub struct BluRayDecoder {
    decoder: Option<(lpcm_bluray::LpcmHeader, Decoder)>,
    limits: Limits,
}

impl BluRayDecoder {
    /// A decoder within `limits`.
    pub fn new(limits: Limits) -> Self {
        Self {
            decoder: None,
            limits,
        }
    }

    /// Decodes the packet data `packet` holds: its header and the samples its size says.
    pub fn decode(&mut self, packet: &[u8]) -> Result<Block<'_>, Error> {
        let header = lpcm_bluray::parse_header(packet)?;
        let samples = packet
            .get(4..4 + usize::from(header.size))
            .ok_or(Error::Truncated {
                at: u64::try_from(packet.len()).unwrap_or(u64::MAX),
            })?;
        let stored = header.channels + header.channels % 2;
        let bytes = header.bits / 8;
        let same = self.decoder.as_ref().is_some_and(|(h, _)| {
            (h.channels, h.sample_rate, h.bits)
                == (header.channels, header.sample_rate, header.bits)
        });
        if !same {
            self.decoder = None;
        }
        let encoding = Encoding::Signed {
            bytes,
            big_endian: true,
        };
        let limits = self.limits;
        let (_, decoder) = self.decoder.get_or_insert_with(|| {
            let decoder = Decoder::new(encoding, stored, header.sample_rate, limits);
            (header, decoder)
        });
        let Audio::Int(block) = decoder.decode(samples)? else {
            return Err(Error::Invalid {
                at: 0,
                what: "Blu-ray LPCM decoded as floats",
            });
        };
        let kept = usize::from(header.channels) * block.len;
        Ok(Block {
            channels: header.channels,
            samples: block.samples.get(..kept).unwrap_or_default(),
            ..block
        })
    }
}

#[cfg(test)]
mod tests;
