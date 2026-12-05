//! FLAC's metadata: the stream marker, metadata blocks and STREAMINFO (RFC 9639, 8.1 and 8.2),
//! as a FLAC file and Matroska's codec private data start, and MP4's `dfLa` box (Encapsulation of
//! FLAC in ISO Base Media File Format, version 0.0.4, 3.3.2).

use pieria_core::Error;

use crate::invalid;

/// The marker a FLAC stream starts with.
pub const MARKER: [u8; 4] = *b"fLaC";

/// The STREAMINFO block's type.
pub const STREAMINFO: u8 = 0;

/// What a STREAMINFO block says about the whole stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamInfo {
    /// The smallest block, in samples, the last block aside.
    pub min_block_size: u16,
    /// The largest block, in samples.
    pub max_block_size: u16,
    /// The smallest frame in bytes, if known.
    pub min_frame_size: Option<u32>,
    /// The largest frame in bytes, if known.
    pub max_frame_size: Option<u32>,
    /// Samples per second; 0 for content that isn't audio.
    pub sample_rate: u32,
    /// Channels, 1 to 8.
    pub channels: u8,
    /// Bits per sample, 4 to 32.
    pub bits_per_sample: u8,
    /// Samples per channel in the whole stream, if known.
    pub total_samples: Option<u64>,
    /// The MD5 checksum of the decoded audio.
    pub md5: [u8; 16],
}

/// One metadata block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MetadataBlock<'a> {
    /// Its type: 0 STREAMINFO, 1 padding, 2 application, 3 seek table, 4 Vorbis comment,
    /// 5 cuesheet, 6 picture.
    pub kind: u8,
    /// Whether it's the last metadata block.
    pub last: bool,
    /// Its contents.
    pub data: &'a [u8],
}

/// Reads the STREAMINFO of a FLAC stream's start: the marker and the metadata blocks after it,
/// STREAMINFO first, as a FLAC file and Matroska's codec private data begin.
pub fn parse_header(data: &[u8]) -> Result<StreamInfo, Error> {
    let blocks = data
        .strip_prefix(&MARKER)
        .ok_or(invalid("a FLAC stream without its marker"))?;
    first_stream_info(blocks)
}

/// Reads the STREAMINFO of a `dfLa` box's body: a version 0 full box header, then metadata
/// blocks, STREAMINFO first.
pub fn parse_dfla(data: &[u8]) -> Result<StreamInfo, Error> {
    let (header, blocks) = data
        .split_first_chunk::<4>()
        .ok_or(Error::Truncated { at: 0 })?;
    if *header != [0; 4] {
        return Err(Error::Unsupported {
            at: 0,
            what: "a dfLa box version or flags other than 0",
        });
    }
    first_stream_info(blocks)
}

/// The metadata blocks in `data`, up to the last one or the end of `data`, whichever comes
/// first. A block that runs past the end of `data` is an error.
pub fn blocks(data: &[u8]) -> impl Iterator<Item = Result<MetadataBlock<'_>, Error>> {
    let mut rest = Some(data);
    std::iter::from_fn(move || {
        let current = rest.take().filter(|r| !r.is_empty())?;
        let at = data.len() - current.len();
        let result = block(current, at).map(|(b, after)| {
            if !b.last {
                rest = Some(after);
            }
            b
        });
        Some(result)
    })
}

/// Reads a STREAMINFO block's contents (RFC 9639, 8.2).
pub fn parse_stream_info(data: &[u8]) -> Result<StreamInfo, Error> {
    let b = data.first_chunk::<34>().ok_or(short(data, 0))?;
    let min_block_size = u16::from_be_bytes([b[0], b[1]]);
    let max_block_size = u16::from_be_bytes([b[2], b[3]]);
    if min_block_size < 16 || max_block_size < 16 {
        return Err(invalid("a FLAC block size the specification forbids"));
    }
    let frame = |[x, y, z]: [u8; 3]| {
        let size = u32::from_be_bytes([0, x, y, z]);
        (size != 0).then_some(size)
    };
    // Then 20 bits of sample rate, 3 of channels minus 1, 5 of bits per sample minus 1 and 36
    // of total samples: 64 bits.
    let packed = u64::from_be_bytes([b[10], b[11], b[12], b[13], b[14], b[15], b[16], b[17]]);
    let total = packed & 0xF_FFFF_FFFF;
    let mut md5 = [0; 16];
    md5.copy_from_slice(&b[18..34]);
    Ok(StreamInfo {
        min_block_size,
        max_block_size,
        min_frame_size: frame([b[4], b[5], b[6]]),
        max_frame_size: frame([b[7], b[8], b[9]]),
        sample_rate: u32::try_from(packed >> 44).unwrap_or(0),
        channels: u8::try_from((packed >> 41) & 0x7).unwrap_or(0) + 1,
        bits_per_sample: u8::try_from((packed >> 36) & 0x1F).unwrap_or(0) + 1,
        total_samples: (total != 0).then_some(total),
        md5,
    })
}

/// The STREAMINFO block that must come first in `blocks`.
fn first_stream_info(data: &[u8]) -> Result<StreamInfo, Error> {
    let (first, _) = block(data, 0)?;
    if first.kind != STREAMINFO {
        return Err(invalid("FLAC metadata that doesn't start with STREAMINFO"));
    }
    parse_stream_info(first.data)
}

/// The metadata block `data` starts with, and what follows it.
fn block(data: &[u8], at: usize) -> Result<(MetadataBlock<'_>, &[u8]), Error> {
    let (header, rest) = data.split_first_chunk::<4>().ok_or(short(data, at))?;
    let [flags, l0, l1, l2] = *header;
    let kind = flags & 0x7F;
    if kind == 127 {
        return Err(invalid(
            "a FLAC metadata block type the specification forbids",
        ));
    }
    let length = usize::try_from(u32::from_be_bytes([0, l0, l1, l2])).unwrap_or(usize::MAX);
    let (contents, after) = rest
        .split_at_checked(length)
        .ok_or(short(data, at.saturating_add(4)))?;
    let b = MetadataBlock {
        kind,
        last: flags & 0x80 != 0,
        data: contents,
    };
    Ok((b, after))
}

fn short(data: &[u8], at: usize) -> Error {
    Error::Truncated {
        at: u64::try_from(at.saturating_add(data.len())).unwrap_or(u64::MAX),
    }
}

#[cfg(test)]
mod tests;
