//! Huffman decoding of the big-values and count1 regions with the measured code books
//! (`tables/huffman.rs`, `docs/observations/mp3-huffman.md`): each codeword is followed by each
//! value's linbits (where the value is 15 and the table has linbits) and sign bit (where it
//! isn't zero), in order.

use std::sync::OnceLock;

use crate::bits::Bits;
use crate::tables::huffman::{PAIR_TABLES, QUADS_0, QUADS_1};

/// Bits the first lookup of a table takes.
const FIRST: u32 = 8;
/// An entry that is a codeword: its length, and its values in the low byte.
const LEAF: u32 = 1 << 31;

/// A code book as lookup tables: the first indexed by the next `FIRST` bits, longer codewords
/// through tables of the bits after.
#[derive(Debug)]
pub(crate) struct Book {
    entries: Vec<u32>,
    /// Bits the first lookup takes: `FIRST`, or fewer if no codeword is that long.
    width: u32,
}

impl Book {
    fn new(codes: &[(u32, u8, u8)]) -> Self {
        let mut entries = Vec::new();
        let list: Vec<Code> = codes
            .iter()
            .map(|&(code, len, value)| (code, u32::from(len), value))
            .collect();
        build(&list, 0, &mut entries);
        let width = list
            .iter()
            .map(|&(_, len, _)| len)
            .max()
            .unwrap_or(1)
            .clamp(1, FIRST);
        Self { entries, width }
    }

    /// Decodes one codeword, giving its packed values.
    pub(crate) fn decode(&self, bits: &mut Bits<'_>) -> u8 {
        let word = bits.peek32();
        let mut index = (word >> (32 - self.width)) as usize;
        let mut used = self.width;
        loop {
            let entry = self.entries.get(index).copied().unwrap_or(LEAF | 1 << 16);
            if entry & LEAF != 0 {
                bits.skip(((entry >> 16) & 0xFF) as usize);
                return entry as u8;
            }
            let width = entry & 0xF;
            let offset = (entry >> 4) as usize;
            let next = if used >= 32 {
                0
            } else {
                (word << used) >> (32 - width)
            };
            index = offset + next as usize;
            used += width;
        }
    }
}

/// A codeword, its length and its values.
type Code = (u32, u32, u8);

/// Fills a table for `codes` (code, length, values), all of whose first `depth` bits are
/// already read, and gives where it starts.
fn build(codes: &[Code], depth: u32, entries: &mut Vec<u32>) -> usize {
    let width = codes
        .iter()
        .map(|&(_, len, _)| len - depth)
        .max()
        .unwrap_or(1)
        .clamp(1, FIRST);
    let start = entries.len();
    entries.resize(start + (1 << width), LEAF | (depth + 1) << 16);
    let end = depth + width;
    let mut longer: Vec<(u32, Vec<Code>)> = Vec::new();
    for &(code, len, value) in codes {
        if len <= end {
            // Every index whose first bits are the codeword's.
            let first = ((code << (end - len)) & ((1 << width) - 1)) as usize;
            let count = 1usize << (end - len);
            for slot in entries.iter_mut().skip(start + first).take(count) {
                *slot = LEAF | len << 16 | u32::from(value);
            }
        } else {
            let prefix = (code >> (len - end)) & ((1 << width) - 1);
            match longer.iter_mut().find(|(p, _)| *p == prefix) {
                Some((_, list)) => list.push((code, len, value)),
                None => longer.push((prefix, vec![(code, len, value)])),
            }
        }
    }
    for (prefix, list) in longer {
        let sub_width = list
            .iter()
            .map(|&(_, len, _)| len - end)
            .max()
            .unwrap_or(1)
            .clamp(1, FIRST);
        let sub = build(&list, end, entries);
        if let Some(slot) = entries.get_mut(start + prefix as usize) {
            *slot = (sub as u32) << 4 | sub_width;
        }
    }
    start
}

/// A pair code book and its linbits.
pub(crate) type PairBook = (Book, u32);

/// Every pair code book by table index (`None` reads no bits), and the two count1 books.
pub(crate) struct Books {
    pub(crate) pairs: Vec<Option<PairBook>>,
    pub(crate) quads: [Book; 2],
}

/// The code books, built on first use.
pub(crate) fn books() -> &'static Books {
    static BOOKS: OnceLock<Books> = OnceLock::new();
    BOOKS.get_or_init(|| Books {
        pairs: PAIR_TABLES
            .iter()
            .map(|table| table.map(|(codes, linbits)| (Book::new(codes), u32::from(linbits))))
            .collect(),
        quads: [Book::new(&QUADS_0), Book::new(&QUADS_1)],
    })
}

/// Reads a pair of values with `table` (and its linbits) into `out`.
pub(crate) fn pair(bits: &mut Bits<'_>, table: &Book, linbits: u32, out: &mut [i32]) {
    let packed = table.decode(bits);
    for (slot, key) in out.iter_mut().zip([packed >> 4, packed & 15]) {
        let mut value = i32::from(key);
        if linbits > 0 && key == 15 {
            value += bits.read(linbits) as i32;
        }
        if value != 0 && bits.bit() {
            value = -value;
        }
        *slot = value;
    }
}

/// Reads a quadruple of values with a count1 book into `out`.
pub(crate) fn quad(bits: &mut Bits<'_>, book: &Book, out: &mut [i32]) {
    let packed = book.decode(bits);
    for (i, slot) in out.iter_mut().enumerate() {
        let mut value = i32::from((packed >> (3 - i)) & 1);
        if value != 0 && bits.bit() {
            value = -value;
        }
        *slot = value;
    }
}

#[cfg(test)]
mod tests;
