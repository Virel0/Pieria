//! The 32-bit CRCs Pieria's containers use, from their parameters in the specifications: the
//! reflected CRC-32 of ISO 3309 (ITU-T V.42) that Matroska's CRC-32 element holds (RFC 9559),
//! the unreflected CRC-32/MPEG-2 that protects MPEG-TS program tables (ITU-T H.222.0, annex A),
//! and Ogg's page checksum (RFC 3533, 6), unreflected from zero. All use the polynomial
//! 0x04C11DB7.

const POLY: u32 = 0x04C1_1DB7;

/// Table for the reflected form, one entry per byte value.
const IEEE: [u32; 256] = table(POLY.reverse_bits(), true);
/// Table for the unreflected form.
const MPEG2: [u32; 256] = table(POLY, false);

/// The CRC-32 of ISO 3309 (as in zip, PNG and Matroska): reflected, starting at all ones and
/// inverted at the end.
pub fn crc32_ieee(data: &[u8]) -> u32 {
    !data.iter().fold(u32::MAX, |crc, &byte| {
        let i = usize::from((crc as u8) ^ byte);
        (crc >> 8) ^ IEEE.get(i).copied().unwrap_or(0)
    })
}

/// CRC-32/MPEG-2: unreflected, starting at all ones, not inverted. Over a whole MPEG-TS section,
/// its own CRC field included, it comes to zero.
pub fn crc32_mpeg2(data: &[u8]) -> u32 {
    data.iter().fold(u32::MAX, |crc, &byte| {
        let i = usize::from(((crc >> 24) as u8) ^ byte);
        (crc << 8) ^ MPEG2.get(i).copied().unwrap_or(0)
    })
}

/// Ogg's page checksum (RFC 3533, 6): unreflected, starting at zero, not inverted. `crc` is the
/// checksum of the bytes before `data`, 0 for none, so a page can be checked in pieces.
pub fn crc32_ogg(crc: u32, data: &[u8]) -> u32 {
    data.iter().fold(crc, |crc, &byte| {
        let i = usize::from(((crc >> 24) as u8) ^ byte);
        (crc << 8) ^ MPEG2.get(i).copied().unwrap_or(0)
    })
}

/// The 256-entry lookup table for `poly`, in reflected or unreflected form.
#[allow(
    clippy::indexing_slicing,
    reason = "a const fn can't use get_mut; i runs from 0 to 255 over a 256-entry table"
)]
const fn table(poly: u32, reflected: bool) -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = if reflected {
            i as u32
        } else {
            (i as u32) << 24
        };
        let mut bit = 0;
        while bit < 8 {
            crc = if reflected {
                if crc & 1 == 1 {
                    (crc >> 1) ^ poly
                } else {
                    crc >> 1
                }
            } else if crc & 0x8000_0000 != 0 {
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
