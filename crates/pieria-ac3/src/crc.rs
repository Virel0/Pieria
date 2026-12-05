//! The CRC that protects an AC-3 sync frame (ETSI TS 102 366, 6.10.1): x^16 + x^15 + x^2 + 1,
//! starting from zero, unreflected. `crc1` is chosen by the encoder so that the CRC of the
//! frame's first 5/8 (after the sync word) is zero, and `crc2` so that the CRC of the rest is.

/// The lookup tables for eight bytes at a time: `TABLES[k][v]` is the CRC of the byte `v`
/// followed by `k` zero bytes, so eight bytes fold in with eight independent lookups.
const TABLES: [[u16; 256]; 8] = tables();

/// The CRC of `data`.
pub(crate) fn crc16(data: &[u8]) -> u16 {
    let table = |k: usize, v: u8| {
        TABLES
            .get(k)
            .and_then(|t| t.get(usize::from(v)))
            .copied()
            .unwrap_or(0)
    };
    let (chunks, rest) = data.as_chunks::<8>();
    let mut crc = 0u16;
    for chunk in chunks {
        // The register's two bytes XOR into the next two of the data.
        let mut bytes = *chunk;
        let [hi, lo] = crc.to_be_bytes();
        bytes[0] ^= hi;
        bytes[1] ^= lo;
        crc = bytes
            .iter()
            .enumerate()
            .fold(0, |sum, (i, &b)| sum ^ table(7 - i, b));
    }
    for &byte in rest {
        crc = (crc << 8) ^ table(0, (crc >> 8) as u8 ^ byte);
    }
    crc
}

/// How many bytes of a frame of `size` bytes the first CRC covers, sync word included: 5/8 of
/// its 16-bit words, rounded down as table 6.34 does.
pub(crate) fn first_part(size: usize) -> usize {
    let words = size / 2;
    2 * ((words >> 1) + (words >> 3))
}

#[allow(
    clippy::indexing_slicing,
    reason = "a const fn can't use get_mut; k runs from 0 to 7 and i from 0 to 255 over tables \
              of those sizes"
)]
const fn tables() -> [[u16; 256]; 8] {
    let mut tables = [[0u16; 256]; 8];
    let mut i = 0;
    while i < 256 {
        let mut crc = (i as u16) << 8;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x8005
            } else {
                crc << 1
            };
            bit += 1;
        }
        tables[0][i] = crc;
        i += 1;
    }
    // Each further table is the one before followed by a zero byte.
    let mut k = 1;
    while k < 8 {
        let mut i = 0;
        while i < 256 {
            let prev = tables[k - 1][i];
            tables[k][i] = (prev << 8) ^ tables[0][(prev >> 8) as usize];
            i += 1;
        }
        k += 1;
    }
    tables
}

#[cfg(test)]
mod tests;
