//! WAV files: RIFF `WAVE` (Microsoft and IBM's Multimedia Programming Interface and Data
//! Specifications 1.0, and Microsoft's `WAVEFORMATEXTENSIBLE` for more channels and depths),
//! RF64 (EBU Tech 3306) and BW64 (ITU-R BS.2088), whose `ds64` chunk carries 64-bit sizes.

use pieria_core::{Error, Limits, Source};

use crate::chunks::{Chunk, Chunks, contents};
use crate::format::{Container, Encoding, PcmFile, default_order, mask_of, wave_order};
use crate::tracks::{WAVE_FLOAT as FLOAT, WAVE_PCM as PCM, wave_format};
use crate::{data_frames, invalid, unsupported};

/// The tag of the extensible format, whose sub-format GUID carries one of those taken.
const EXTENSIBLE: u16 = 0xFFFE;

/// The sub-format GUID after its first two bytes, the format tag, as written in the file
/// (`XXXXXXXX-0000-0010-8000-00AA00389B71`, its first three fields little-endian).
const GUID_TAIL: [u8; 14] = [0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xAA, 0, 0x38, 0x9B, 0x71];

/// What a `fmt ` chunk says.
struct Format {
    encoding: Encoding,
    channels: u8,
    sample_rate: u32,
    valid_bits: u8,
    order: Option<Vec<u32>>,
}

/// Reads the chunks of a WAV, RF64 or BW64 file, after its 12-byte header.
pub(crate) fn read<S: Source + ?Sized>(
    source: &S,
    container: Container,
    limits: &Limits,
) -> Result<PcmFile, Error> {
    let mut chunks = Chunks::new(12, false, limits);
    let mut format = None;
    let mut data = None;
    let mut ds64_data = None;
    while let Some(chunk) = chunks.next(source)? {
        match &chunk.id {
            b"ds64" if container != Container::Wave => {
                ds64_data = Some(ds64_size(source, chunk)?);
            }
            b"fmt " => format = Some(parse_fmt(source, chunk)?),
            b"data" => {
                let size = match data_size(chunk, ds64_data) {
                    None if container != Container::Wave => {
                        return Err(invalid(chunk.at, "a data chunk sized by a missing ds64"));
                    }
                    size => size.unwrap_or(u64::from(chunk.size)),
                };
                chunks.skip(chunk.at, size);
                data = Some((chunk.at, size));
            }
            _ => {}
        }
        if format.is_some() && data.is_some() {
            break;
        }
    }
    let format = format.ok_or(invalid(12, "a WAV file without a fmt chunk"))?;
    let (data_at, size) = data.ok_or(invalid(12, "a WAV file without a data chunk"))?;
    let frame = u64::from(format.channels) * u64::from(format.encoding.bytes());
    let order = format.order;
    Ok(PcmFile {
        container,
        sample_rate: format.sample_rate,
        channels: format.channels,
        encoding: format.encoding,
        valid_bits: format.valid_bits,
        speakers: order.as_deref().map(mask_of),
        order: order.unwrap_or_default(),
        data_at,
        frames: data_frames(source, data_at, size, frame),
    })
}

/// The size of the samples a `ds64` chunk gives.
pub(crate) fn ds64_size<S: Source + ?Sized>(source: &S, chunk: Chunk) -> Result<u64, Error> {
    let [.., d0, d1, d2, d3, d4, d5, d6, d7] =
        contents::<_, 16>(source, chunk, 24, "a ds64 chunk shorter than 24 bytes")?;
    Ok(u64::from_le_bytes([d0, d1, d2, d3, d4, d5, d6, d7]))
}

/// The size of the samples in the data chunk `chunk`, which the `ds64` chunk's size `ds64` may
/// give in its place; `None` where neither says.
pub(crate) fn data_size(chunk: Chunk, ds64: Option<u64>) -> Option<u64> {
    if chunk.size == u32::MAX {
        ds64
    } else {
        Some(u64::from(chunk.size))
    }
}

/// Reads a `fmt ` chunk: `WAVEFORMATEX`, or `WAVEFORMATEXTENSIBLE` with its valid bits, channel
/// mask and sub-format.
fn parse_fmt<S: Source + ?Sized>(source: &S, chunk: Chunk) -> Result<Format, Error> {
    let b: [u8; 40] = contents(source, chunk, 16, "a fmt chunk shorter than 16 bytes")?;
    let u16_at = |i: usize| u16::from_le_bytes([byte(&b, i), byte(&b, i + 1)]);
    let u32_at = |i: usize| u32::from_le_bytes([0, 1, 2, 3].map(|k| byte(&b, i + k)));
    let at = chunk.at;
    let (mut tag, channels, sample_rate) = (u16_at(0), u16_at(2), u32_at(4));
    let (block_align, bits) = (u16_at(12), u16_at(14));
    let (mut valid, mut mask) = (bits, None);
    if tag == EXTENSIBLE {
        if chunk.size < 40 || u16_at(16) < 22 {
            return Err(invalid(
                at + 16,
                "an extensible fmt chunk shorter than 40 bytes",
            ));
        }
        if b.get(26..) != Some(&GUID_TAIL[..]) {
            return Err(unsupported(
                at + 24,
                "a WAV sub-format other than PCM or float",
            ));
        }
        (tag, valid, mask) = (u16_at(24), u16_at(18), Some(u32_at(20)));
        if valid == 0 {
            valid = bits;
        }
    }
    let channels = u8::try_from(channels)
        .map_err(|_| unsupported(at + 2, "a WAV file of more than 255 channels"))?;
    if channels == 0 || sample_rate == 0 {
        return Err(invalid(
            at + 2,
            "a WAV file of no channels or a sample rate of 0",
        ));
    }
    let bytes = bits.div_ceil(8);
    let encoding = wave_format(tag, bits).ok_or(match tag {
        PCM | FLOAT => unsupported(at + 14, "a WAV sample size not taken"),
        _ => unsupported(at, "a WAV format other than PCM or float"),
    })?;
    if valid > bits || valid == 0 {
        return Err(invalid(at + 18, "more valid bits than a sample holds"));
    }
    if u32::from(block_align) != u32::from(channels) * u32::from(bytes) {
        return Err(unsupported(
            at + 12,
            "a WAV block size other than one sample per channel",
        ));
    }
    let order = match mask {
        Some(mask) => wave_order(mask, channels),
        None => default_order(channels, false),
    };
    Ok(Format {
        encoding,
        channels,
        sample_rate,
        valid_bits: u8::try_from(valid).unwrap_or(32),
        order,
    })
}

/// Byte `i` of `b`, or 0.
fn byte(b: &[u8], i: usize) -> u8 {
    b.get(i).copied().unwrap_or(0)
}

#[cfg(test)]
mod tests;
