//! Writing a frame header (RFC 9639, 9.1) for a fixed block size stream: the sync code, the
//! block size, sample rate, channel and bit depth codes, the frame number coded like UTF-8, the
//! sizes and rate that need bytes of their own, and the CRC-8.

use crate::crc::crc8;

/// The largest frame header: 4 bytes, a 6-byte frame number, 2 bytes of block size, 2 of
/// sample rate and the CRC.
pub(crate) const MAX_LEN: usize = 15;

/// A frame header's fields, as the encoder knows them.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Header {
    /// Samples per channel in the frame, 1 to 65535.
    pub(crate) block_size: u32,
    /// Samples per second, as STREAMINFO says.
    pub(crate) sample_rate: u32,
    /// The channel code: channels less one for independent channels, 8 to 10 for left/side,
    /// side/right and mid/side.
    pub(crate) channel_code: u8,
    /// Bits per sample, as STREAMINFO says.
    pub(crate) bits_per_sample: u8,
    /// The frame's number, below 2^31.
    pub(crate) number: u32,
}

/// Writes `header` with its CRC-8, giving its length.
pub(crate) fn write(header: &Header, out: &mut [u8; MAX_LEN]) -> usize {
    let (size_code, size_bytes) = block_size_code(header.block_size);
    let (rate_code, rate_bytes) = sample_rate_code(header.sample_rate);
    let mut len = 0;
    let head = [
        0xFF,
        0xF8,
        size_code << 4 | rate_code,
        header.channel_code << 4 | depth_code(header.bits_per_sample) << 1,
    ];
    let (number, number_len) = coded_number(header.number);
    for part in [
        &head[..],
        number.get(..number_len).unwrap_or_default(),
        size_bytes.0.get(..size_bytes.1).unwrap_or_default(),
        rate_bytes.0.get(..rate_bytes.1).unwrap_or_default(),
    ] {
        push(out, &mut len, part);
    }
    let crc = crc8(out.get(..len).unwrap_or_default());
    push(out, &mut len, &[crc]);
    len
}

/// Puts `bytes` into `out` from `len` on, moving `len` past them.
fn push(out: &mut [u8; MAX_LEN], len: &mut usize, bytes: &[u8]) {
    if let Some(to) = out.get_mut(*len..*len + bytes.len()) {
        to.copy_from_slice(bytes);
    }
    *len += bytes.len();
}

/// Big-endian bytes and how many of them to write.
type Extra = ([u8; 2], usize);

/// The block size code (9.1.1) and the bytes it needs after the frame number.
fn block_size_code(n: u32) -> (u8, Extra) {
    let none = ([0, 0], 0);
    match n {
        192 => (1, none),
        576 | 1152 | 2304 | 4608 => (2 + (n / 576).trailing_zeros() as u8, none),
        256 | 512 | 1024 | 2048 | 4096 | 8192 | 16384 | 32768 => (n.trailing_zeros() as u8, none),
        _ if n <= 256 => (6, ([(n - 1) as u8, 0], 1)),
        _ => (7, (((n - 1) as u16).to_be_bytes(), 2)),
    }
}

/// The sample rate code (9.1.2) and the bytes it needs; 0 leaves the rate to STREAMINFO.
fn sample_rate_code(rate: u32) -> (u8, Extra) {
    let none = ([0, 0], 0);
    let coded = match rate {
        88_200 => 1,
        176_400 => 2,
        192_000 => 3,
        8_000 => 4,
        16_000 => 5,
        22_050 => 6,
        24_000 => 7,
        32_000 => 8,
        44_100 => 9,
        48_000 => 10,
        96_000 => 11,
        _ => 0,
    };
    if coded != 0 {
        return (coded, none);
    }
    if rate.is_multiple_of(1000) && rate / 1000 <= 255 {
        (12, ([(rate / 1000) as u8, 0], 1))
    } else if rate <= 0xFFFF {
        (13, ((rate as u16).to_be_bytes(), 2))
    } else if rate.is_multiple_of(10) && rate / 10 <= 0xFFFF {
        (14, (((rate / 10) as u16).to_be_bytes(), 2))
    } else {
        (0, none)
    }
}

/// The bit depth code (9.1.4); 0 leaves the depth to STREAMINFO.
fn depth_code(bits: u8) -> u8 {
    match bits {
        8 => 1,
        12 => 2,
        16 => 4,
        20 => 5,
        24 => 6,
        32 => 7,
        _ => 0,
    }
}

/// A frame number below 2^31 coded like UTF-8 (9.1.5): seven bits in one byte, or a first byte
/// whose leading ones count the bytes, then bytes of `10` and six bits each.
fn coded_number(number: u32) -> ([u8; 6], usize) {
    let mut out = [0u8; 6];
    if number < 0x80 {
        out[0] = number as u8;
        return (out, 1);
    }
    // Each byte after the first carries six bits; the first carries 7 - len bits.
    let len = match number {
        0x80..0x800 => 2,
        0x800..0x1_0000 => 3,
        0x1_0000..0x20_0000 => 4,
        0x20_0000..0x400_0000 => 5,
        _ => 6,
    };
    for (i, slot) in out.iter_mut().enumerate().take(len).skip(1) {
        let shift = 6 * (len - 1 - i);
        *slot = 0x80 | ((number >> shift) & 0x3F) as u8;
    }
    let lead = !(0xFFu8 >> len);
    out[0] = lead | (number >> (6 * (len - 1))) as u8;
    (out, len)
}

#[cfg(test)]
mod tests;
