//! Writing RGBA pictures as PNG files (W3C's PNG specification, third edition), so a subtitle
//! picture can be looked at or handed to a player as an image. The pixel data is stored, not
//! compressed: zlib's wrapper (RFC 1950) around DEFLATE's stored blocks (RFC 1951, 3.2.4),
//! which any PNG reader takes. Subtitle pictures are small and mostly a few colours, so this
//! costs a little size and saves writing a compressor.

use pieria_bits::crc32_ieee;
use pieria_core::{Error, Limits};
use pieria_inflate::adler32;

/// PNG's signature, the first eight bytes of every file.
const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1A, b'\n'];
/// The most bytes one stored DEFLATE block holds.
const STORED_MAX: usize = 65_535;

/// The PNG file of an RGBA picture `width` by `height` pixels, four bytes a pixel row by row
/// with straight alpha, within `limits`. Refused if `rgba` doesn't hold exactly that many
/// pixels, or a side is 0 (PNG allows neither).
pub fn png(width: u32, height: u32, rgba: &[u8], limits: &Limits) -> Result<Vec<u8>, Error> {
    let row = usize::try_from(width)
        .ok()
        .and_then(|w| w.checked_mul(4))
        .ok_or(Error::Invalid {
            at: 0,
            what: "a picture too wide to address",
        })?;
    let rows = usize::try_from(height).unwrap_or(usize::MAX);
    if width == 0 || height == 0 || Some(rgba.len()) != row.checked_mul(rows) {
        return Err(Error::Invalid {
            at: 0,
            what: "a picture whose pixels don't fill its size",
        });
    }
    // Each row starts with its filter type, 0 for none.
    let raw_len = row.saturating_add(1).saturating_mul(rows);
    let blocks = raw_len.div_ceil(STORED_MAX).max(1);
    let size = raw_len
        .saturating_add(blocks.saturating_mul(5))
        .saturating_add(64);
    let mut out =
        Vec::with_capacity(limits.allocation(u64::try_from(size).unwrap_or(u64::MAX), 0)?);
    out.extend_from_slice(&SIGNATURE);
    let mut header = Vec::with_capacity(13);
    header.extend_from_slice(&width.to_be_bytes());
    header.extend_from_slice(&height.to_be_bytes());
    // Eight bits a sample, colour type 6 (RGBA), deflate, adaptive filtering, no interlace.
    header.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &header);
    let mut raw = Vec::with_capacity(raw_len);
    for line in rgba.chunks(row) {
        raw.push(0);
        raw.extend_from_slice(line);
    }
    chunk(&mut out, b"IDAT", &zlib_stored(&raw));
    chunk(&mut out, b"IEND", &[]);
    Ok(out)
}

/// A chunk: its length, type, data and the CRC of its type and data.
fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    let length = u32::try_from(data.len()).unwrap_or(u32::MAX);
    out.extend_from_slice(&length.to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32_ieee(out.get(start..).unwrap_or_default());
    out.extend_from_slice(&crc.to_be_bytes());
}

/// `data` in a zlib stream of stored DEFLATE blocks.
fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let blocks = data.len().div_ceil(STORED_MAX).max(1);
    let mut out = Vec::with_capacity(data.len() + blocks * 5 + 6);
    // Deflate with a 32 KiB window, no dictionary, the fastest level; 0x7801 is a multiple of
    // 31 as RFC 1950 asks.
    out.extend_from_slice(&[0x78, 0x01]);
    let mut pieces = data.chunks(STORED_MAX).peekable();
    if pieces.peek().is_none() {
        out.extend_from_slice(&[1, 0, 0, 0xFF, 0xFF]);
    }
    while let Some(piece) = pieces.next() {
        let last = u8::from(pieces.peek().is_none());
        let length = u16::try_from(piece.len()).unwrap_or(u16::MAX);
        out.push(last);
        out.extend_from_slice(&length.to_le_bytes());
        out.extend_from_slice(&(!length).to_le_bytes());
        out.extend_from_slice(piece);
    }
    out.extend_from_slice(&adler32(data).to_be_bytes());
    out
}

#[cfg(test)]
mod tests;
