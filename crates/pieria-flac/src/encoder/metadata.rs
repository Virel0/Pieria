//! The start of a FLAC stream as the encoder writes it (RFC 9639, 8): the `fLaC` marker, the
//! STREAMINFO block, and optionally a Vorbis comment block with the caller's tags (8.6) and a
//! padding block (8.3).

use pieria_core::Error;
use pieria_headers::flac::{MARKER, STREAMINFO, StreamInfo};

/// Where a native FLAC file's 34 bytes of STREAMINFO start: after the marker and the block's
/// header. A file written before the audio was known gets its final STREAMINFO there.
pub const STREAMINFO_AT: u64 = 8;

/// The vendor string of the Vorbis comment block.
const VENDOR: &str = "Pieria";

/// The padding block's type.
const PADDING: u8 = 1;

/// The Vorbis comment block's type.
const VORBIS_COMMENT: u8 = 4;

/// The largest metadata block, whose length has 24 bits.
const MAX_BLOCK: usize = (1 << 24) - 1;

/// STREAMINFO's 34 bytes (RFC 9639, 8.2). A sample count of 2^36 or more is written as 0,
/// unknown, as is a frame size of 2^24 bytes or more.
pub fn stream_info_block(info: &StreamInfo) -> [u8; 34] {
    let mut out = [0u8; 34];
    let frame = |size: Option<u32>| {
        let size = size.filter(|&s| s < 1 << 24).unwrap_or(0);
        let [_, a, b, c] = size.to_be_bytes();
        [a, b, c]
    };
    let total = info.total_samples.filter(|&t| t < 1 << 36).unwrap_or(0);
    let packed = (u64::from(info.sample_rate & 0xF_FFFF) << 44)
        | (u64::from(info.channels.saturating_sub(1) & 0x7) << 41)
        | (u64::from(info.bits_per_sample.saturating_sub(1) & 0x1F) << 36)
        | total;
    let parts: [&[u8]; 6] = [
        &info.min_block_size.to_be_bytes(),
        &info.max_block_size.to_be_bytes(),
        &frame(info.min_frame_size),
        &frame(info.max_frame_size),
        &packed.to_be_bytes(),
        &info.md5,
    ];
    let mut at = 0;
    for part in parts {
        if let Some(to) = out.get_mut(at..at + part.len()) {
            to.copy_from_slice(part);
        }
        at += part.len();
    }
    out
}

/// What Matroska's codec private data and, without the marker, MP4's `dfLa` box carry for a
/// FLAC track: the marker and the STREAMINFO block, marked the last.
pub fn codec_private(info: &StreamInfo) -> Vec<u8> {
    let mut out = MARKER.to_vec();
    block_header(&mut out, STREAMINFO, true, 34);
    out.extend_from_slice(&stream_info_block(info));
    out
}

/// The start of a native FLAC file, up to its first frame: the marker, STREAMINFO, a Vorbis
/// comment block if `tags` has any, and a padding block of `padding` bytes if that isn't 0.
///
/// Each tag is a field name and its value, as in `("TITLE", "A title")`; a name is ASCII from
/// space to `}`, `=` aside (the Vorbis comment rules RFC 9639, 8.6 refers to). A tag out of shape,
/// or tags or padding too large for a metadata block, are refused. Before the audio is known,
/// give [`Encoder::stream_info`](crate::Encoder::stream_info) and write the final STREAMINFO
/// at [`STREAMINFO_AT`] once [`Encoder::finish`](crate::Encoder::finish) gives it.
pub fn file_header(
    info: &StreamInfo,
    tags: &[(&str, &str)],
    padding: u32,
) -> Result<Vec<u8>, Error> {
    let mut out = MARKER.to_vec();
    block_header(&mut out, STREAMINFO, tags.is_empty() && padding == 0, 34);
    out.extend_from_slice(&stream_info_block(info));
    if !tags.is_empty() {
        let comment = vorbis_comment(tags)?;
        block_header(&mut out, VORBIS_COMMENT, padding == 0, comment.len());
        out.extend_from_slice(&comment);
    }
    if padding != 0 {
        let len = usize::try_from(padding).unwrap_or(usize::MAX);
        if len > MAX_BLOCK {
            return Err(too_large(out.len()));
        }
        block_header(&mut out, PADDING, true, len);
        out.resize(out.len() + len, 0);
    }
    Ok(out)
}

/// A Vorbis comment block's contents: the vendor string, then each tag as `NAME=value`, every
/// length a 32-bit little-endian number.
fn vorbis_comment(tags: &[(&str, &str)]) -> Result<Vec<u8>, Error> {
    // Every length is checked against MAX_BLOCK first, so it fits 32 bits.
    let length = |n: usize| u32::try_from(n).unwrap_or(u32::MAX).to_le_bytes();
    let mut out = Vec::new();
    out.extend_from_slice(&length(VENDOR.len()));
    out.extend_from_slice(VENDOR.as_bytes());
    out.extend_from_slice(&length(tags.len()));
    for (index, (name, value)) in tags.iter().enumerate() {
        let good = |b: u8| (0x20..=0x7D).contains(&b) && b != b'=';
        if name.is_empty() || !name.bytes().all(good) {
            return Err(Error::Invalid {
                at: index as u64,
                what: "a tag name that isn't ASCII from space to '}' without '='",
            });
        }
        let len = name.len() + 1 + value.len();
        if out.len() + 4 + len > MAX_BLOCK {
            return Err(too_large(index));
        }
        out.extend_from_slice(&length(len));
        out.extend_from_slice(name.as_bytes());
        out.push(b'=');
        out.extend_from_slice(value.as_bytes());
    }
    Ok(out)
}

/// A metadata block's header: whether it's the last, its type and its length.
fn block_header(out: &mut Vec<u8>, kind: u8, last: bool, len: usize) {
    let [_, a, b, c] = u32::try_from(len.min(MAX_BLOCK)).unwrap_or(0).to_be_bytes();
    out.extend_from_slice(&[kind | if last { 0x80 } else { 0 }, a, b, c]);
}

fn too_large(at: usize) -> Error {
    Error::Invalid {
        at: at as u64,
        what: "tags or padding too large for a FLAC metadata block",
    }
}

#[cfg(test)]
mod tests;
