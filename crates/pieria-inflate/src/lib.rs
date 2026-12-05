//! DEFLATE decompression (RFC 1951) and the zlib wrapper around it (RFC 1950), for the
//! containers that compress what they store: Matroska tracks compressed with zlib, first.
//!
//! The whole output is built in memory, and its size is checked against
//! [`Limits::max_allocation`](pieria_core::Limits) before every allocation, so a small stream
//! that expands without end (a decompression bomb) stops with an error at the limit instead of
//! taking the machine's memory.

#![forbid(unsafe_code)]

mod bits;
mod huffman;
mod inflate;
mod output;
#[cfg(test)]
mod testing;

use pieria_core::{Error, Limits};

use crate::bits::Bits;

/// The deflate stream in `data`, decompressed, within `limits`. Bytes after the stream's last
/// block are ignored. Errors give positions in `data`.
pub fn inflate(data: &[u8], limits: &Limits) -> Result<Vec<u8>, Error> {
    let mut bits = Bits::new(data, 0);
    inflate::blocks(&mut bits, data.len(), limits)
}

/// The zlib stream in `data` (RFC 1950), decompressed, within `limits`: its header checked, its
/// Adler-32 checksum verified. Streams that need a preset dictionary are refused, as no format
/// Pieria reads defines one. Bytes after the checksum are ignored. Errors give positions in
/// `data`.
pub fn zlib(data: &[u8], limits: &Limits) -> Result<Vec<u8>, Error> {
    let [cmf, flg] = *data.first_chunk::<2>().ok_or(Error::Truncated {
        at: as_u64(data.len()),
    })?;
    if cmf & 0x0F != 8 {
        return Err(invalid(0, "a zlib compression method other than deflate"));
    }
    // The window is 2^(CINFO + 8) bytes, at most 32 KiB.
    if cmf >> 4 > 7 {
        return Err(invalid(0, "a zlib window larger than 32 KiB"));
    }
    if !(u16::from(cmf) << 8 | u16::from(flg)).is_multiple_of(31) {
        return Err(invalid(1, "a zlib header whose check bits don't match"));
    }
    if flg & 0x20 != 0 {
        return Err(Error::Unsupported {
            at: 1,
            what: "a zlib stream that needs a preset dictionary",
        });
    }
    let mut bits = Bits::new(data, 2);
    let out = inflate::blocks(&mut bits, data.len(), limits)?;
    let at = bits.at();
    let stored = bits.bytes(4)?;
    let stored = u32::from_be_bytes(*stored.first_chunk::<4>().ok_or(Error::Truncated { at })?);
    if stored != adler32(&out) {
        return Err(invalid(at, "a zlib checksum that doesn't match the data"));
    }
    Ok(out)
}

/// The Adler-32 checksum of `data` (RFC 1950, section 8.2).
pub fn adler32(data: &[u8]) -> u32 {
    const BASE: u32 = 65521;
    // The most bytes summed before either sum could pass 2^32 − 1, starting below BASE: the
    // largest n with (n + 1)(BASE − 1) + 255·n(n + 1)/2 under 2^32.
    const RUN: usize = 5552;
    let (mut s1, mut s2) = (1u32, 0u32);
    for run in data.chunks(RUN) {
        for &b in run {
            s1 += u32::from(b);
            s2 += s1;
        }
        s1 %= BASE;
        s2 %= BASE;
    }
    s2 << 16 | s1
}

pub(crate) fn invalid(at: u64, what: &'static str) -> Error {
    Error::Invalid { at, what }
}

pub(crate) fn as_u64(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests;
