//! AIFF and AIFF-C files (Apple's Audio Interchange File Format 1.3, and its AIFF-C revision):
//! an IFF `FORM` whose `COMM` chunk describes the samples and whose `SSND` chunk holds them,
//! big-endian unless AIFF-C's compression type says otherwise.

use pieria_core::{Error, Limits, Source};

use crate::chunks::{Chunks, contents};
use crate::format::{Container, Encoding, PcmFile, default_order, mask_of};
use crate::{data_frames, invalid, unsupported};

/// What a `COMM` chunk says.
struct Common {
    channels: u8,
    frames: u32,
    sample_size: u8,
    sample_rate: u32,
    encoding: Encoding,
}

/// Reads the chunks of an AIFF or AIFF-C file, after its 12-byte header.
pub(crate) fn read<S: Source + ?Sized>(
    source: &S,
    container: Container,
    limits: &Limits,
) -> Result<PcmFile, Error> {
    let mut chunks = Chunks::new(12, true, limits);
    let (mut common, mut sound) = (None, None);
    while let Some(chunk) = chunks.next(source)? {
        match &chunk.id {
            b"COMM" => {
                let min = if container == Container::AiffC {
                    22
                } else {
                    18
                };
                let b: [u8; 22] = contents(source, chunk, min, "a COMM chunk too short")?;
                common = Some(parse_common(b, container, chunk.at)?);
            }
            b"SSND" => {
                let [o0, o1, o2, o3, ..] =
                    contents::<_, 8>(source, chunk, 8, "an SSND chunk shorter than 8 bytes")?;
                let offset = u64::from(u32::from_be_bytes([o0, o1, o2, o3]));
                let size = u64::from(chunk.size).saturating_sub(8 + offset);
                sound = Some((chunk.at + 8 + offset, size));
            }
            _ => {}
        }
        if common.is_some() && sound.is_some() {
            break;
        }
    }
    let common = common.ok_or(invalid(12, "an AIFF file without a COMM chunk"))?;
    // A file of no frames needn't have a sound chunk.
    let (data_at, size) = sound.unwrap_or((chunks_end(source), 0));
    let frame = u64::from(common.channels) * u64::from(common.encoding.bytes());
    let order = default_order(common.channels, true);
    Ok(PcmFile {
        container,
        sample_rate: common.sample_rate,
        channels: common.channels,
        encoding: common.encoding,
        valid_bits: common.sample_size,
        speakers: order.as_deref().map(mask_of),
        order: order.unwrap_or_default(),
        data_at,
        frames: data_frames(source, data_at, size, frame).min(u64::from(common.frames)),
    })
}

/// Where the source ends, for a sound chunk that isn't there.
fn chunks_end<S: Source + ?Sized>(source: &S) -> u64 {
    source.size().unwrap_or(0)
}

/// Reads a `COMM` chunk's first 22 bytes: channels, frames, sample size, the sample rate as an
/// 80-bit extended float, and AIFF-C's compression type.
fn parse_common(b: [u8; 22], container: Container, at: u64) -> Result<Common, Error> {
    let [c0, c1, f0, f1, f2, f3, s0, s1, rate @ .., k0, k1, k2, k3] = b;
    let channels = i16::from_be_bytes([c0, c1]);
    let channels = match u8::try_from(channels) {
        Ok(0) => return Err(invalid(at, "an AIFF file of no channels")),
        Ok(n) => n,
        Err(_) if channels < 0 => return Err(invalid(at, "an AIFF file of no channels")),
        Err(_) => return Err(unsupported(at, "an AIFF file of more than 255 channels")),
    };
    let sample_size = i16::from_be_bytes([s0, s1]);
    let sample_rate = extended_rate(rate).ok_or(invalid(at + 8, "an AIFF sample rate below 1"))?;
    let sample_rate = u32::try_from(sample_rate)
        .map_err(|_| unsupported(at + 8, "an AIFF sample rate of 2^32 or more"))?;
    let kind = match container {
        Container::AiffC => [k0, k1, k2, k3],
        _ => *b"NONE",
    };
    let int = |big_endian| match u8::try_from(sample_size) {
        Ok(bits @ 1..=32) => Ok((
            bits,
            Encoding::Signed {
                bytes: bits.div_ceil(8),
                big_endian,
            },
        )),
        _ => Err(unsupported(
            at + 6,
            "an AIFF sample size outside 1 to 32 bits",
        )),
    };
    let float = |bytes: u8| {
        (
            bytes * 8,
            Encoding::Float {
                bytes,
                big_endian: true,
            },
        )
    };
    let (sample_size, encoding) = match &kind {
        b"NONE" | b"twos" => int(true)?,
        b"sowt" => int(false)?,
        b"fl32" | b"FL32" => float(4),
        b"fl64" | b"FL64" => float(8),
        _ => return Err(unsupported(at + 18, "an AIFF-C compression type not taken")),
    };
    Ok(Common {
        channels,
        frames: u32::from_be_bytes([f0, f1, f2, f3]),
        sample_size,
        sample_rate,
        encoding,
    })
}

/// An 80-bit IEEE 754 extended float (a sign bit, a 15-bit exponent biased by 16383, and a
/// 64-bit mantissa with its integer bit) as a whole number, rounded to the nearest; `None` for
/// one that rounds below 1, is negative or isn't a number.
fn extended_rate(b: [u8; 10]) -> Option<u64> {
    let [e0, e1, m @ ..] = b;
    let exponent = i32::from(u16::from_be_bytes([e0, e1]));
    let mantissa = u64::from_be_bytes(m);
    // Unbiased: the value is the mantissa times 2^(shift - 63).
    let shift = exponent - 16383;
    if exponent & 0x8000 != 0 || !(-1..=63).contains(&shift) {
        return None;
    }
    let whole = if shift < 0 {
        0
    } else {
        mantissa >> (63 - shift)
    };
    let half = if shift < 63 {
        (mantissa >> (62 - shift)) & 1
    } else {
        0
    };
    Some(whole + half).filter(|&rate| rate > 0)
}

#[cfg(test)]
mod tests;
