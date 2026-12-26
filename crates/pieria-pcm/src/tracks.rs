//! PCM carried in other containers, frame by frame as their readers hand it out: the encoding of
//! a Matroska or QuickTime PCM track, for a [`Decoder`], and Blu-ray's and DVD's LPCM packets,
//! which carry headers of their own.

use pieria_core::audio::Block;
use pieria_core::{Error, Limits};
use pieria_headers::{lpcm_bluray, lpcm_dvd};

use crate::format::Encoding;
use crate::samples::{Audio, Decoder};

/// `WAVEFORMATEX`'s format tags of integer PCM and IEEE floats.
pub(crate) const WAVE_PCM: u16 = 1;
pub(crate) const WAVE_FLOAT: u16 = 3;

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

/// The encoding of the PCM a `WAVEFORMATEX` describes, by its format tag (the sub-format's for
/// `WAVEFORMATEXTENSIBLE`) and bits a sample: little-endian integers of 8 bits (unsigned) to 32,
/// each in whole bytes, or floats of 32 or 64 bits. `None` for other tags and depths.
pub fn wave_format(tag: u16, bits: u16) -> Option<Encoding> {
    let bytes = u8::try_from(bits.div_ceil(8)).ok()?;
    match (tag, bits) {
        (WAVE_PCM, 8) => Some(Encoding::Unsigned8),
        (WAVE_PCM, 9..=32) => Some(Encoding::Signed {
            bytes,
            big_endian: false,
        }),
        (WAVE_FLOAT, 32 | 64) => Some(Encoding::Float {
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

/// Decodes DVD LPCM packets: each PES packet's data after what every DVD audio packet starts
/// with, a 3-byte header (`pieria_headers::lpcm_dvd`) then big-endian samples. Those of 20 and
/// 24 bits come four at a time (mono's two), whatever the channels: their high 16 bits, then
/// the rest of each. A packet can end anywhere, and the next goes on from there (observed,
/// `docs/observations/program-stream.md`).
#[derive(Debug, Clone)]
pub struct DvdDecoder {
    header: Option<lpcm_dvd::LpcmHeader>,
    /// The bytes after the last whole group of samples.
    bytes: Vec<u8>,
    /// The samples after the last whole frame, and room for the next packet's.
    samples: Vec<i32>,
    planar: Vec<i32>,
    limits: Limits,
}

impl DvdDecoder {
    /// A decoder within `limits`.
    pub fn new(limits: Limits) -> Self {
        Self {
            header: None,
            bytes: Vec::new(),
            samples: Vec::new(),
            planar: Vec::new(),
            limits,
        }
    }

    /// Forgets what the packet before left over, where the next one doesn't go on from it: its
    /// header doesn't say, and the samples would be put together wrongly from there on.
    pub fn restart(&mut self) {
        self.bytes.clear();
        self.samples.clear();
    }

    /// Decodes the packet data `packet` holds, its header and samples, with what the packet
    /// before left over. The block has no samples where not even one frame is whole yet.
    pub fn decode(&mut self, packet: &[u8]) -> Result<Block<'_>, Error> {
        let header = lpcm_dvd::parse_header(packet)?;
        if self.header != Some(header) {
            self.header = Some(header);
            self.bytes.clear();
            self.samples.clear();
        }
        let data = packet.get(lpcm_dvd::HEADER..).unwrap_or_default();
        // A sample takes at least two bytes and becomes four, twice.
        let held = self.bytes.len().saturating_add(data.len());
        self.limits.allocation(held as u64 * 5, 0)?;
        self.bytes.extend_from_slice(data);
        let together = if header.channels == 1 { 2 } else { 4 };
        let used = match header.bits {
            16 => {
                let (whole, _) = self.bytes.as_chunks::<2>();
                self.samples
                    .extend(whole.iter().map(|&b| i32::from(i16::from_be_bytes(b))));
                whole.len() * 2
            }
            bits => split_samples(&self.bytes, bits, together, &mut self.samples),
        };
        self.bytes.drain(..used);
        let channels = usize::from(header.channels);
        let len = self.samples.len() / channels;
        self.planar.clear();
        for channel in 0..channels {
            let own = self.samples.iter().skip(channel).step_by(channels);
            self.planar.extend(own.take(len));
        }
        self.samples.drain(..len * channels);
        Ok(Block {
            sample_rate: header.sample_rate,
            bits_per_sample: header.bits,
            channels: header.channels,
            len,
            samples: &self.planar,
        })
    }
}

/// Puts the samples of the whole groups in `data` into `out`, each of `together` samples of
/// `bits` bits (20 or 24): the high 16 bits of all, then the low bits of all, 4 or 8 each. Says
/// how many bytes those groups take.
fn split_samples(data: &[u8], bits: u8, together: usize, out: &mut Vec<i32>) -> usize {
    let high = together * 2;
    let group = together * usize::from(bits) / 8;
    let mut used = 0;
    for whole in data.chunks_exact(group) {
        let (highs, lows) = whole.split_at(high);
        for (i, &pair) in highs.as_chunks::<2>().0.iter().enumerate() {
            let top = i32::from(i16::from_be_bytes(pair));
            let low = |at: usize| lows.get(at).copied().map_or(0, i32::from);
            out.push(match bits {
                20 if i % 2 == 0 => top << 4 | low(i / 2) >> 4,
                20 => top << 4 | low(i / 2) & 0xF,
                _ => top << 8 | low(i),
            });
        }
        used += group;
    }
    used
}

#[cfg(test)]
mod tests;
