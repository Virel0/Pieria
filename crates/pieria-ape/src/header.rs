// Ported from Monkey's Audio, Copyright 2000-2027 Matthew T. Ashland, under the 3-clause BSD
// licence in this crate's LICENSE-MONKEYS-AUDIO.
//! The header a Monkey's Audio file starts with, after any ID3v2 tag: from version 3.98 a
//! descriptor, whose sizes say where everything else is, and a header, and before that one
//! header with everything in it. Both end with the seek table, where each frame starts, and the
//! header of the file the audio came from, stored whole.

use pieria_core::Error;

/// What the descriptor and the header of version 3.98 and later are long; longer ones would hold
/// what later versions add at their ends.
const DESCRIPTOR: u32 = 52;
const HEADER: u32 = 24;
/// What a header older than version 3.98 is long, without its two optional fields.
const OLD: usize = 32;
/// The oldest version decoded: 3.93, the first with today's filters.
pub(crate) const OLDEST: u16 = 3930;
/// Blocks a frame of versions 3.93 and 3.94 holds; later ones hold [`LATER`] until version 3.98
/// wrote the number in the file.
const EARLIER: u32 = 73_728;
const LATER: u32 = 4 * EARLIER;
/// The most blocks a frame may hold: as many as the maker's decoder takes.
const MOST: u32 = 1_000_000;
/// The same, at the insane level.
const MOST_INSANE: u32 = 10_000_000;

/// Bits of a header's format flags.
pub(crate) mod flag {
    /// Samples are 8 bits, in files older than version 3.98.
    pub(crate) const BITS_8: u16 = 1;
    /// A peak level follows the header, in files older than version 3.98.
    pub(crate) const PEAK: u16 = 1 << 2;
    /// Samples are 24 bits, in files older than version 3.98.
    pub(crate) const BITS_24: u16 = 1 << 3;
    /// The seek table's length follows the header, in files older than version 3.98.
    pub(crate) const SEEK_ELEMENTS: u16 = 1 << 4;
    /// The file the audio came from had a plain WAV header, which isn't stored.
    pub(crate) const PLAIN_WAV: u16 = 1 << 5;
    /// Samples are floats.
    pub(crate) const FLOAT: u16 = 1 << 12;
}

/// How hard the encoder worked, which says what filters a decoder runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    /// No filter.
    Fast,
    /// One filter, of 16 samples.
    Normal,
    /// One filter, of 64 samples.
    High,
    /// Two filters, the longer of 256 samples.
    ExtraHigh,
    /// Three filters, the longest of 1280 samples.
    Insane,
}

impl Level {
    fn new(number: u16, at: u64) -> Result<Self, Error> {
        Ok(match number {
            1000 => Self::Fast,
            2000 => Self::Normal,
            3000 => Self::High,
            4000 => Self::ExtraHigh,
            5000 => Self::Insane,
            _ => {
                return Err(Error::Unsupported {
                    at,
                    what: "a Monkey's Audio compression level that isn't one of the five",
                });
            }
        })
    }
}

/// What a Monkey's Audio file's header says of its audio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Info {
    /// The format's version, times a thousand: 3990 in files written since 2003.
    pub version: u16,
    /// The compression level.
    pub level: Level,
    /// Samples per second.
    pub sample_rate: u32,
    /// How many channels, 1 to 32.
    pub channels: u8,
    /// Bits per sample: 8, 16, 24 or 32.
    pub bits_per_sample: u8,
    /// Whether samples are 32-bit floats.
    pub float: bool,
    /// Samples per channel in every frame but the last.
    pub frame_samples: u32,
    /// Samples per channel in the last frame.
    pub last_frame_samples: u32,
    /// How many frames the file has, at least 1.
    pub frames: u32,
    /// The speakers of the file's channels, a bit for each as in a WAV file's channel mask;
    /// 0 where the WAV header the file keeps has none, or the file keeps no WAV header.
    pub mask: u32,
}

impl Info {
    /// Samples per channel in the whole file.
    pub fn samples(&self) -> u64 {
        u64::from(self.frames.saturating_sub(1)) * u64::from(self.frame_samples)
            + u64::from(self.last_frame_samples)
    }

    /// Bytes a sample of every channel takes in the file the audio came from.
    pub(crate) fn block_bytes(&self) -> usize {
        usize::from(self.channels) * usize::from(self.bits_per_sample / 8)
    }

    /// Samples per channel in frame `index`.
    pub(crate) fn samples_in(&self, index: u32) -> u32 {
        if index.saturating_add(1) == self.frames {
            self.last_frame_samples
        } else {
            self.frame_samples
        }
    }
}

/// A header, and where what follows it is, counted from the file's marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Header {
    pub(crate) info: Info,
    /// Where the seek table is, and how many frame starts it holds.
    pub(crate) seek_at: u64,
    pub(crate) seek_elements: u32,
    /// Where the stored header of the file the audio came from is, and its length.
    pub(crate) stored_at: u64,
    pub(crate) stored: u32,
    /// Where the frames end, and after them the end stored of the file the audio came from, if
    /// the header says.
    pub(crate) end: Option<u64>,
}

/// Reads `data`'s little-endian numbers one after the other.
struct Fields<'a>(&'a [u8]);

impl Fields<'_> {
    fn short(&mut self) -> Option<u16> {
        let (bytes, rest) = self.0.split_first_chunk()?;
        self.0 = rest;
        Some(u16::from_le_bytes(*bytes))
    }

    fn long(&mut self) -> Option<u32> {
        let (bytes, rest) = self.0.split_first_chunk()?;
        self.0 = rest;
        Some(u32::from_le_bytes(*bytes))
    }
}

impl Header {
    /// The header in `data`, which starts at the file's marker, `at` bytes into the file.
    pub(crate) fn parse(data: &[u8], at: u64) -> Result<Self, Error> {
        let cut = || Error::Truncated { at };
        let mut fields = Fields(data.get(4..).unwrap_or_default());
        let version = fields.short().ok_or_else(cut)?;
        if version < OLDEST {
            return Err(Error::Unsupported {
                at,
                what: "Monkey's Audio older than version 3.93",
            });
        }
        let header = if version >= 3980 {
            Self::current(data, version, at)?.ok_or_else(cut)?
        } else {
            Self::old(&mut fields, version, at)?.ok_or_else(cut)?
        };
        header.info.check(at)?;
        Ok(header)
    }

    /// The descriptor and header of version 3.98 and later.
    fn current(data: &[u8], version: u16, at: u64) -> Result<Option<Self>, Error> {
        let mut fields = Fields(data.get(8..).unwrap_or_default());
        let mut sizes = [0u32; 7];
        for size in &mut sizes {
            let Some(value) = fields.long() else {
                return Ok(None);
            };
            *size = value;
        }
        let [descriptor, header, seek, stored, low, high, after] = sizes;
        if descriptor < DESCRIPTOR || header < HEADER {
            return Err(Error::Invalid {
                at,
                what: "a Monkey's Audio header too short for its fields",
            });
        }
        let mut fields = Fields(data.get(descriptor as usize..).unwrap_or_default());
        (|| {
            let (level, flags) = (fields.short()?, fields.short()?);
            let (frame_samples, last_frame_samples) = (fields.long()?, fields.long()?);
            let frames = fields.long()?;
            let (bits, channels) = (fields.short()?, fields.short()?);
            let sample_rate = fields.long()?;
            Some(Level::new(level, at).map(|level| {
                let seek_at = u64::from(descriptor) + u64::from(header);
                let stored_at = seek_at + u64::from(seek);
                let frames_at = stored_at + u64::from(stored);
                let frames_len = u64::from(high) << 32 | u64::from(low);
                let end = frames_at.checked_add(frames_len);
                Self {
                    info: Info {
                        version,
                        level,
                        sample_rate,
                        // More than 255 of either is refused with the rest.
                        channels: u8::try_from(channels).unwrap_or(0),
                        bits_per_sample: u8::try_from(bits).unwrap_or(0),
                        float: flags & flag::FLOAT != 0,
                        frame_samples,
                        last_frame_samples,
                        frames,
                        mask: 0,
                    },
                    seek_at,
                    seek_elements: seek / 4,
                    stored_at,
                    stored: if flags & flag::PLAIN_WAV == 0 {
                        stored
                    } else {
                        0
                    },
                    end: end.and_then(|end| end.checked_add(after.into())),
                }
            }))
        })()
        .transpose()
    }

    /// The header of versions before 3.98.
    fn old(fields: &mut Fields<'_>, version: u16, at: u64) -> Result<Option<Self>, Error> {
        (|| {
            let (level, flags, channels) = (fields.short()?, fields.short()?, fields.short()?);
            let sample_rate = fields.long()?;
            let (stored, _after) = (fields.long()?, fields.long()?);
            let (frames, last_frame_samples) = (fields.long()?, fields.long()?);
            let mut end = OLD as u64;
            if flags & flag::PEAK != 0 {
                fields.long()?;
                end += 4;
            }
            let mut seek_elements = frames;
            if flags & flag::SEEK_ELEMENTS != 0 {
                seek_elements = fields.long()?;
                end += 4;
            }
            let stored = if flags & flag::PLAIN_WAV == 0 {
                stored
            } else {
                0
            };
            Some(Level::new(level, at).map(|level| Self {
                info: Info {
                    version,
                    level,
                    sample_rate,
                    channels: u8::try_from(channels).unwrap_or(0),
                    bits_per_sample: match flags & (flag::BITS_8 | flag::BITS_24) {
                        0 => 16,
                        flag::BITS_24 => 24,
                        _ => 8,
                    },
                    float: false,
                    frame_samples: if version >= 3950 { LATER } else { EARLIER },
                    last_frame_samples,
                    frames,
                    mask: 0,
                },
                seek_at: end + u64::from(stored),
                seek_elements,
                stored_at: end,
                stored,
                end: None,
            }))
        })()
        .transpose()
    }
}

impl Info {
    /// Refuses what no encoder writes, and what isn't decoded.
    fn check(&self, at: u64) -> Result<(), Error> {
        let invalid = |what| Err(Error::Invalid { at, what });
        if self.frames == 0 {
            return invalid("a Monkey's Audio file without frames");
        }
        let most = if self.level == Level::Insane {
            MOST_INSANE
        } else {
            MOST
        };
        if self.frame_samples == 0
            || self.frame_samples > most
            || self.last_frame_samples > self.frame_samples
        {
            return invalid("Monkey's Audio frames of an impossible length");
        }
        if self.channels == 0 || self.channels > 32 {
            return invalid("Monkey's Audio with no channel or more than 32");
        }
        if !matches!(self.bits_per_sample, 8 | 16 | 24 | 32)
            || (self.float && self.bits_per_sample != 32)
        {
            return invalid("Monkey's Audio of an impossible sample size");
        }
        if self.version < 3950 && (self.level == Level::Insane || self.channels > 2) {
            return invalid("a Monkey's Audio level or channel count its version doesn't have");
        }
        Ok(())
    }
}

/// The channel mask of the WAV header in `stored`, the header a Monkey's Audio file keeps of the
/// file it was made from: 0 for a header with none, and for other kinds of file.
pub(crate) fn mask(stored: &[u8]) -> u32 {
    let wav = matches!(stored.get(..4), Some(b"RIFF" | b"RF64" | b"BW64"));
    let mut chunks = stored.get(12..).filter(|_| wav).unwrap_or_default();
    while let Some((head, rest)) = chunks.split_first_chunk::<8>() {
        let [a, b, c, d, size @ ..] = *head;
        let size = u32::from_le_bytes(size) as usize;
        if [a, b, c, d] == *b"fmt " {
            // The format tag 0xFFFE (WAVE_FORMAT_EXTENSIBLE), then the mask at byte 20.
            let extensible = size >= 40 && rest.starts_with(&[0xFE, 0xFF]);
            return rest
                .get(20..24)
                .filter(|_| extensible)
                .and_then(|m| m.first_chunk())
                .map_or(0, |m| u32::from_le_bytes(*m));
        }
        chunks = rest.get(size.next_multiple_of(2)..).unwrap_or_default();
    }
    0
}

#[cfg(test)]
mod tests;
