//! The two CRCs that protect a FLAC frame (RFC 9639, 9.1.8 and 9.3): CRC-8 with the polynomial
//! x^8 + x^2 + x + 1 over the frame header, and CRC-16 with x^16 + x^15 + x^2 + 1 over the whole
//! frame. Both start at zero, are unreflected and aren't inverted at the end.

/// CRC-8's lookup table, one entry per byte value.
const CRC8: [u8; 256] = crc8_table();

/// CRC-16's lookup tables for sixteen bytes at a time: `CRC16[k][v]` is the CRC of the byte `v`
/// followed by `k` zero bytes, so sixteen bytes can be folded in with sixteen lookups and no
/// dependency between them. The whole frame goes through this CRC, so its speed counts.
const CRC16: [[u16; 256]; 16] = crc16_tables();

/// The CRC-8 of `data`.
pub(crate) fn crc8(data: &[u8]) -> u8 {
    data.iter().fold(0, |crc, &byte| {
        CRC8.get(usize::from(crc ^ byte)).copied().unwrap_or(0)
    })
}

/// The CRC-16 of `data`: by carry-less multiplication where the processor has it and `data`
/// is long enough (see [`crate::simd`]), else by the tables.
pub(crate) fn crc16(data: &[u8]) -> u16 {
    match crate::simd::fold_crc16(data) {
        Some((folded, tail)) => crc16_by_table(tail, crc16_by_table(&folded, 0)),
        None => crc16_by_table(data, 0),
    }
}

/// The CRC-16 of `data` by the tables, starting from `crc`, as if the data before it had left
/// that.
pub(crate) fn crc16_by_table(data: &[u8], mut crc: u16) -> u16 {
    let (chunks, rest) = data.as_chunks::<16>();
    let table = |k: usize, v: u8| {
        CRC16
            .get(k)
            .and_then(|t| t.get(usize::from(v)))
            .copied()
            .unwrap_or(0)
    };
    for chunk in chunks {
        // The register's state is the same as its bytes XORed into the next two of the data.
        let [hi, lo] = crc.to_be_bytes();
        let mut bytes = *chunk;
        bytes[0] ^= hi;
        bytes[1] ^= lo;
        crc = bytes
            .iter()
            .enumerate()
            .fold(0, |sum, (i, &b)| sum ^ table(15 - i, b));
    }
    for &byte in rest {
        crc = (crc << 8) ^ table(0, ((crc >> 8) as u8) ^ byte);
    }
    crc
}

#[allow(
    clippy::indexing_slicing,
    reason = "a const fn can't use get_mut; i runs from 0 to 255 over a 256-entry table"
)]
const fn crc8_table() -> [u8; 256] {
    let mut table = [0u8; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = i as u8;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 0x80 != 0 {
                (crc << 1) ^ 0x07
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

#[allow(
    clippy::indexing_slicing,
    reason = "a const fn can't use get_mut; k runs over the 16 tables, i and the top byte of a \
              16-bit value over 256 entries"
)]
const fn crc16_tables() -> [[u16; 256]; 16] {
    let mut tables = [[0u16; 256]; 16];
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
    let mut k = 1;
    while k < 16 {
        let mut i = 0;
        while i < 256 {
            // One more zero byte after what table k - 1 covers.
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
