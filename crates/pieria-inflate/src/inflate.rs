//! Deflate's blocks (RFC 1951, section 3.2): stored, with fixed Huffman codes, and with codes
//! the block describes; and the output they build, kept within the limits.

use pieria_core::{Error, Limits};

use crate::bits::Bits;
use crate::huffman::{END, KIND, LITERAL, MATCH, Table, UNDEFINED, extra, value};
use crate::invalid;
use crate::output::Output;

/// Bits the literal/length table looks up at once; most codes are shorter.
const LITERAL_ROOT: u32 = 10;
/// Bits the distance table looks up at once.
const DISTANCE_ROOT: u32 = 8;

/// Lengths 3 to 258 by code 257 to 285: the first of each code's lengths, and how many extra
/// bits pick among them (section 3.2.5).
const LENGTHS: [(u16, u8); 29] = [
    (3, 0),
    (4, 0),
    (5, 0),
    (6, 0),
    (7, 0),
    (8, 0),
    (9, 0),
    (10, 0),
    (11, 1),
    (13, 1),
    (15, 1),
    (17, 1),
    (19, 2),
    (23, 2),
    (27, 2),
    (31, 2),
    (35, 3),
    (43, 3),
    (51, 3),
    (59, 3),
    (67, 4),
    (83, 4),
    (99, 4),
    (115, 4),
    (131, 5),
    (163, 5),
    (195, 5),
    (227, 5),
    (258, 0),
];

/// Distances 1 to 32,768 by code 0 to 29, as [`LENGTHS`] (section 3.2.5).
const DISTANCES: [(u16, u8); 30] = [
    (1, 0),
    (2, 0),
    (3, 0),
    (4, 0),
    (5, 1),
    (7, 1),
    (9, 2),
    (13, 2),
    (17, 3),
    (25, 3),
    (33, 4),
    (49, 4),
    (65, 5),
    (97, 5),
    (129, 6),
    (193, 6),
    (257, 7),
    (385, 7),
    (513, 8),
    (769, 8),
    (1025, 9),
    (1537, 9),
    (2049, 10),
    (3073, 10),
    (4097, 11),
    (6145, 11),
    (8193, 12),
    (12289, 12),
    (16385, 13),
    (24577, 13),
];

/// The order a dynamic block gives its code length code's lengths in (section 3.2.7).
const CODE_LENGTH_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

/// Every block of the stream `bits` is at, decompressed, within `limits`; `input` is the
/// stream's length, which sizes the first allocation.
pub(crate) fn blocks(bits: &mut Bits<'_>, input: usize, limits: &Limits) -> Result<Vec<u8>, Error> {
    let mut out = Output::new(input, limits);
    let mut fixed = None;
    loop {
        let last = bits.take(1)? == 1;
        let at = bits.at();
        match bits.take(2)? {
            0 => stored(bits, &mut out)?,
            1 => {
                if fixed.is_none() {
                    fixed = Some(fixed_tables(at)?);
                }
                if let Some((literals, distances)) = &fixed {
                    codes(bits, literals, distances, &mut out)?;
                }
            }
            2 => {
                let (literals, distances) = dynamic_tables(bits)?;
                codes(bits, &literals, &distances, &mut out)?;
            }
            _ => return Err(invalid(at, "a deflate block of the reserved type")),
        }
        if last {
            return Ok(out.finish());
        }
    }
}

/// A stored block: its length, that length's complement, and the bytes (section 3.2.4).
fn stored(bits: &mut Bits<'_>, out: &mut Output) -> Result<(), Error> {
    let at = bits.at();
    let header = bits.bytes(4)?;
    let [l0, l1, n0, n1] = *header.first_chunk::<4>().ok_or(bits.ended())?;
    let len = u16::from_le_bytes([l0, l1]);
    if len != !u16::from_le_bytes([n0, n1]) {
        return Err(invalid(
            at,
            "a stored block whose length and its complement differ",
        ));
    }
    let data = bits.bytes(usize::from(len))?;
    out.extend(data, at)
}

/// The fixed codes (section 3.2.6). Literal/length codes 286 and 287 and distance codes 30 and
/// 31 complete the codes but never occur in valid data.
fn fixed_tables(at: u64) -> Result<(Table, Table), Error> {
    let mut lengths = [8u8; 288];
    for (symbol, len) in lengths.iter_mut().enumerate() {
        *len = match symbol {
            0..=143 => 8,
            144..=255 => 9,
            256..=279 => 7,
            _ => 8,
        };
    }
    Ok((
        Table::with(&lengths, LITERAL_ROOT, at, literal)?,
        Table::with(&[5; 32], DISTANCE_ROOT, at, distance)?,
    ))
}

/// A dynamic block's codes, from the code lengths at its start (section 3.2.7).
fn dynamic_tables(bits: &mut Bits<'_>) -> Result<(Table, Table), Error> {
    let at = bits.at();
    let literals = bits.take(5)? as usize + 257;
    let distances = bits.take(5)? as usize + 1;
    let code_lengths = bits.take(4)? as usize + 4;
    if literals > 286 {
        return Err(invalid(at, "more than 286 literal/length codes"));
    }
    let mut order = [0u8; 19];
    for &symbol in CODE_LENGTH_ORDER.iter().take(code_lengths) {
        if let Some(len) = order.get_mut(symbol) {
            *len = bits.take(3)? as u8;
        }
    }
    let lengths_code = Table::new(&order, 7, at)?;
    let mut lengths = [0u8; 286 + 32];
    let total = literals + distances;
    read_lengths(
        bits,
        &lengths_code,
        lengths.get_mut(..total).unwrap_or_default(),
        at,
    )?;
    let (literal_lengths, distance_lengths) = lengths.split_at(literals);
    if literal_lengths.get(256).copied().unwrap_or(0) == 0 {
        return Err(invalid(at, "a deflate block without an end-of-block code"));
    }
    Ok((
        Table::with(literal_lengths, LITERAL_ROOT, at, literal)?,
        Table::with(
            distance_lengths.get(..distances).unwrap_or_default(),
            DISTANCE_ROOT,
            at,
            distance,
        )?,
    ))
}

/// Code lengths in the code-length code (section 3.2.7), until `lengths` is full: 0 to 15 as
/// they are, 16 to repeat the last 3 to 6 times, 17 and 18 for runs of 3 to 10 and 11 to 138
/// zeros. A run may go on from the literal/length lengths into the distance lengths.
fn read_lengths(
    bits: &mut Bits<'_>,
    code: &Table,
    lengths: &mut [u8],
    at: u64,
) -> Result<(), Error> {
    let mut i = 0;
    while i < lengths.len() {
        let symbol = value(code.decode(bits)?);
        let (len, repeat) = match symbol {
            0..=15 => (symbol as u8, 1),
            16 => {
                let previous = i
                    .checked_sub(1)
                    .and_then(|p| lengths.get(p))
                    .copied()
                    .ok_or(invalid(at, "a repeated code length with none before it"))?;
                (previous, 3 + bits.take(2)? as usize)
            }
            17 => (0, 3 + bits.take(3)? as usize),
            _ => (0, 11 + bits.take(7)? as usize),
        };
        lengths
            .get_mut(i..i + repeat)
            .ok_or(invalid(at, "code lengths repeated past the last code"))?
            .fill(len);
        i += repeat;
    }
    Ok(())
}

/// A Huffman-coded block's literals and matches, up to its end-of-block code (section 3.2.5).
fn codes(
    bits: &mut Bits<'_>,
    literals: &Table,
    distances: &Table,
    out: &mut Output,
) -> Result<(), Error> {
    loop {
        // 48 bits hold the longest literal/length code, its extra bits, the longest distance
        // code and its extra bits: 15 + 5 + 15 + 13. A refill gives at least 56, so literals
        // mostly come several to a refill.
        if bits.held() < 48 {
            bits.refill();
        }
        let entry = literals.decode(bits)?;
        match entry & KIND {
            LITERAL => {
                out.push(value(entry) as u8, bits.at())?;
                continue;
            }
            END => return Ok(()),
            UNDEFINED => return Err(invalid(bits.at(), "a length code deflate doesn't define")),
            _ => {}
        }
        let at = bits.at();
        let length = (value(entry) + bits.take(extra(entry))?) as usize;
        let entry = distances.decode(bits)?;
        if entry & KIND != MATCH {
            return Err(invalid(at, "a distance code deflate doesn't define"));
        }
        let distance = (value(entry) + bits.take(extra(entry))?) as usize;
        out.copy(distance, length, at)?;
    }
}

/// What literal/length symbol `n` means (section 3.2.5).
fn literal(n: usize) -> u32 {
    match n {
        0..=255 => (n as u32) << 16 | LITERAL,
        256 => END,
        _ => meaning(LENGTHS.get(n - 257)),
    }
}

/// What distance symbol `n` means (section 3.2.5).
fn distance(n: usize) -> u32 {
    meaning(DISTANCES.get(n))
}

/// The entry bits for a match's base and extra bits, if deflate defines its symbol.
fn meaning(base_extra: Option<&(u16, u8)>) -> u32 {
    match base_extra {
        Some(&(base, extra)) => u32::from(base) << 16 | MATCH | u32::from(extra) << 4,
        None => UNDEFINED,
    }
}

#[cfg(test)]
mod tests;
