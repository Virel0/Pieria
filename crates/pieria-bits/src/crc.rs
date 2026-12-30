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
    crc32_ieee_after(0, data)
}

/// [`crc32_ieee`] of data in pieces: `crc` is that of the bytes before `data`, 0 for none. Eight
/// bytes are taken at a time, as [`crc32_ogg`] takes them, for the seconds of samples one covers
/// in Monkey's Audio.
pub fn crc32_ieee_after(crc: u32, data: &[u8]) -> u32 {
    let (words, rest) = data.as_chunks::<8>();
    let crc = words.iter().fold(!crc, |crc, word| {
        let [a, b, c, d, e, f, g, h] = *word;
        let x = crc ^ u32::from_le_bytes([a, b, c, d]);
        let at = |k: usize, byte: u32| {
            let table = IEEE8.get(k).unwrap_or(&IEEE);
            table.get((byte & 0xFF) as usize).copied().unwrap_or(0)
        };
        at(7, x)
            ^ at(6, x >> 8)
            ^ at(5, x >> 16)
            ^ at(4, x >> 24)
            ^ at(3, u32::from(e))
            ^ at(2, u32::from(f))
            ^ at(1, u32::from(g))
            ^ at(0, u32::from(h))
    });
    !rest.iter().fold(crc, |crc, &byte| {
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
/// checksum of the bytes before `data`, 0 for none, so a page can be checked in pieces. Eight
/// bytes are taken at a time through eight tables, each the one before shifted a byte further
/// (slicing by eight), as Ogg's pages run to 64 KiB and every one is checked.
pub fn crc32_ogg(crc: u32, data: &[u8]) -> u32 {
    let (words, rest) = data.as_chunks::<8>();
    let crc = words.iter().fold(crc, |crc, word| {
        let [a, b, c, d, e, f, g, h] = *word;
        let x = crc ^ u32::from_be_bytes([a, b, c, d]);
        let at = |k: usize, byte: u32| {
            let table = OGG8.get(k).unwrap_or(&MPEG2);
            table.get((byte & 0xFF) as usize).copied().unwrap_or(0)
        };
        at(7, x >> 24)
            ^ at(6, x >> 16)
            ^ at(5, x >> 8)
            ^ at(4, x)
            ^ at(3, u32::from(e))
            ^ at(2, u32::from(f))
            ^ at(1, u32::from(g))
            ^ at(0, u32::from(h))
    });
    rest.iter().fold(crc, |crc, &byte| {
        let i = usize::from(((crc >> 24) as u8) ^ byte);
        (crc << 8) ^ MPEG2.get(i).copied().unwrap_or(0)
    })
}

/// The unreflected table, then that table for a byte followed by one to seven zero bytes.
const OGG8: [[u32; 256]; 8] = slices(MPEG2, false);
/// The same of the reflected table.
const IEEE8: [[u32; 256]; 8] = slices(IEEE, true);

/// Table `k` gives the CRC of a byte followed by `k` zero bytes: table `k - 1`'s entry moved on
/// a byte through the first table.
#[allow(
    clippy::indexing_slicing,
    reason = "a const fn can't use get; k runs to 7 over 8 tables and i to 255 over 256 entries"
)]
const fn slices(first: [u32; 256], reflected: bool) -> [[u32; 256]; 8] {
    let mut tables = [first; 8];
    let mut k = 1;
    while k < 8 {
        let mut i = 0;
        while i < 256 {
            let before = tables[k - 1][i];
            tables[k][i] = if reflected {
                (before >> 8) ^ first[(before & 0xFF) as usize]
            } else {
                (before << 8) ^ first[(before >> 24) as usize]
            };
            i += 1;
        }
        k += 1;
    }
    tables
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
