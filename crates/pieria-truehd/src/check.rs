//! The checks a TrueHD stream carries, as Dolby's bitstream description (2018) defines them:
//! the major sync's CRC-16 (x^16 + x^5 + x^3 + x^2 + 1, from zero), a restart header's CRC-8
//! (x^8 + x^4 + x^3 + x^2 + 1, from zero), a substream segment's CRC-8 (x^8 + x^6 + x^5 + x + 1,
//! from 0xA2) and its parity (the exclusive-or of its bytes and 0xA9). Each CRC is the remainder
//! of the bits, shifted into the register one at a time at the bottom as the description's
//! algorithm for the segment's shows, divided by its polynomial: no zeros are appended, nothing
//! is reflected or inverted. The lossless check, a parity of the decoded samples, is in
//! [`LosslessCheck`]; it comes from the MLP patent US 6,611,212 and observation.

/// The major sync's polynomial, without its x^16 term.
const MAJOR_SYNC_POLY: u16 = 0x002D;
/// The restart header's polynomial, without its x^8 term.
const RESTART_POLY: u8 = 0x1D;
/// The substream segment's polynomial, without its x^8 term.
const SEGMENT_POLY: u8 = 0x63;
/// Where the substream segment's CRC starts.
const SEGMENT_INIT: u8 = 0xA2;
/// What a substream segment's parity and an EXTRA_DATA parity are exclusive-ored with, so that
/// a stream of zeros fails them.
pub(crate) const PARITY_INIT: u8 = 0xA9;

/// The segment CRC's lookup table.
const SEGMENT_TABLE: [u8; 256] = table8(SEGMENT_POLY);
/// The major sync CRC's lookup table.
const MAJOR_SYNC_TABLE: [u16; 256] = table16(MAJOR_SYNC_POLY);

/// The CRC-16 of the bytes of a major sync.
pub(crate) fn major_sync_crc(data: &[u8]) -> u16 {
    data.iter().fold(0, |crc, &byte| {
        let i = usize::from(crc >> 8);
        ((crc << 8) | u16::from(byte)) ^ MAJOR_SYNC_TABLE.get(i).copied().unwrap_or(0)
    })
}

/// The CRC-8 and parity of a substream segment's bytes.
pub(crate) fn segment_checks(data: &[u8]) -> (u8, u8) {
    let mut crc = SEGMENT_INIT;
    let mut parity = PARITY_INIT;
    for &byte in data {
        crc = SEGMENT_TABLE.get(usize::from(crc)).copied().unwrap_or(0) ^ byte;
        parity ^= byte;
    }
    (crc, parity)
}

/// The CRC-8 of a restart header: the bits of `data` from bit `start` up to bit `end`, most
/// significant first. Restart headers don't start on a byte, so this goes a bit at a time;
/// there is one per substream every few dozen access units.
pub(crate) fn restart_crc(data: &[u8], start: u64, end: u64) -> u8 {
    let mut crc = 0u8;
    for at in start..end {
        let byte = usize::try_from(at / 8)
            .ok()
            .and_then(|i| data.get(i))
            .copied()
            .unwrap_or(0);
        let bit = (byte >> (7 - (at % 8))) & 1;
        let top = crc >> 7;
        crc = (crc << 1) | bit;
        if top == 1 {
            crc ^= RESTART_POLY;
        }
    }
    crc
}

/// The exclusive-or of all the 4-bit nibbles of `data`.
pub(crate) fn nibbles(data: &[u8]) -> u8 {
    data.iter().fold(0, |x, &b| x ^ (b >> 4) ^ (b & 0x0F))
}

/// The lossless check of the samples between two restart points: each 24-bit sample rotated
/// left by its channel's number in the matrix (channels numbered from 0), all exclusive-ored
/// together, and the three bytes of that exclusive-ored into one (US 6,611,212, "Stream
/// integrity"; the direction of the rotation and which channel numbers are used were observed,
/// `docs/observations/truehd-decoding.md`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct LosslessCheck(u32);

impl LosslessCheck {
    /// Takes in `samples` of matrix channel `channel`.
    pub(crate) fn add(&mut self, channel: usize, samples: &[i32]) {
        let x = samples
            .iter()
            .fold(0u32, |x, &s| x ^ (s.cast_unsigned() & 0x00FF_FFFF));
        let k = u32::try_from(channel % 24).unwrap_or(0);
        let rotated = ((x << k) | (x >> ((24 - k) % 24))) & 0x00FF_FFFF;
        self.0 ^= if k == 0 { x } else { rotated };
    }

    /// The 8-bit check value.
    pub(crate) fn value(self) -> u8 {
        let x = self.0;
        (x ^ (x >> 8) ^ (x >> 16)) as u8
    }
}

/// The remainders of each byte value times x^8, divided by `poly` (with its x^8 term).
#[allow(
    clippy::indexing_slicing,
    reason = "a const fn can't use get_mut; i runs from 0 to 255 over a 256-entry table"
)]
const fn table8(poly: u8) -> [u8; 256] {
    let mut table = [0u8; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = i as u8;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 0x80 != 0 {
                (crc << 1) ^ poly
            } else {
                crc << 1
            };
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
}

/// The remainders of each byte value times x^16, divided by `poly` (with its x^16 term).
#[allow(
    clippy::indexing_slicing,
    reason = "a const fn can't use get_mut; i runs from 0 to 255 over a 256-entry table"
)]
const fn table16(poly: u16) -> [u16; 256] {
    let mut table = [0u16; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = (i as u16) << 8;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ poly
            } else {
                crc << 1
            };
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
}

#[cfg(test)]
mod tests;
