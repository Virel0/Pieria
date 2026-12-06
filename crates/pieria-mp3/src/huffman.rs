//! Huffman decoding of the big-values and count1 regions with the measured code books
//! (`tables/huffman.rs`, `docs/observations/mp3-huffman.md`): each codeword is followed by each
//! value's linbits (where the value is 15 and the table has linbits) and sign bit (where it
//! isn't zero), in order.

use std::sync::OnceLock;

use crate::bits::Bits;
use crate::tables::huffman::{PAIR_TABLES, QUADS_0, QUADS_1};

/// Bits the first lookup of a table takes.
const FIRST: u32 = 8;
/// An entry that is a codeword: its length in bits 16 to 23, its values in the low 16 bits.
const LEAF: u32 = 1 << 31;
/// A leaf whose length takes in the values' sign bits and whose values are signed: a pair's as
/// two bytes, a quadruple's as four nibbles, first value highest. Other leaves hold a pair's
/// unsigned values in the low byte, four bits each, for a value of 15, whose linbits come
/// before its sign.
const SIGNED: u32 = 1 << 30;

/// What a code book's codewords stand for.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Pair,
    Quad,
}

/// A code book as lookup tables: the first indexed by the next `FIRST` bits, longer codewords
/// through tables of the bits after. Each codeword is also entered with every choice of the
/// sign bits that follow it, where nothing comes between, so one lookup gives signed values.
#[derive(Debug)]
pub(crate) struct Book {
    entries: Vec<u32>,
    /// Bits the first lookup takes: `FIRST`, or fewer if no codeword is that long.
    width: u32,
    #[cfg(test)]
    kind: Kind,
}

impl Book {
    fn new(codes: &[(u32, u8, u8)], kind: Kind) -> Self {
        let mut entries = Vec::new();
        let mut list: Vec<Code> = Vec::new();
        for &(code, len, value) in codes {
            let keys: Vec<u8> = match kind {
                Kind::Pair => vec![value >> 4, value & 15],
                Kind::Quad => (0..4).rev().map(|i| (value >> i) & 1).collect(),
            };
            if keys.contains(&15) {
                list.push((code, u32::from(len), u32::from(value)));
                continue;
            }
            let signs = keys.iter().filter(|&&k| k != 0).count() as u32;
            for s in 0..1u32 << signs {
                let mut left = signs;
                let mut payload = SIGNED;
                for (i, &k) in keys.iter().enumerate() {
                    let mut v = i32::from(k);
                    if k != 0 {
                        left -= 1;
                        if s >> left & 1 == 1 {
                            v = -v;
                        }
                    }
                    let (bits, at) = match kind {
                        Kind::Pair => (0xFF, 8 * (1 - i as u32)),
                        Kind::Quad => (0xF, 4 * (3 - i as u32)),
                    };
                    payload |= (v as u32 & bits) << at;
                }
                list.push((code << signs | s, u32::from(len) + signs, payload));
            }
        }
        build(&list, 0, &mut entries);
        let width = list
            .iter()
            .map(|&(_, len, _)| len)
            .max()
            .unwrap_or(1)
            .clamp(1, FIRST);
        Self {
            entries,
            width,
            #[cfg(test)]
            kind,
        }
    }

    /// Decodes one codeword, giving its packed values (unsigned, four bits each) and reading no
    /// sign bits.
    #[cfg(test)]
    pub(crate) fn decode(&self, bits: &mut Bits<'_>) -> u8 {
        bits.refill();
        let entry = self.lookup(bits.word());
        let mut len = (entry >> 16) & 0xFF;
        let mut packed = entry as u8;
        if entry & SIGNED != 0 {
            let values: Vec<i32> = match self.kind {
                Kind::Pair => vec![
                    i32::from((entry >> 8) as u8 as i8),
                    i32::from(entry as u8 as i8),
                ],
                Kind::Quad => (0..4)
                    .map(|i| ((entry << (16 + 4 * i)) as i32) >> 28)
                    .collect(),
            };
            len -= values.iter().filter(|&&v| v != 0).count() as u32;
            let width = if self.kind == Kind::Pair { 4 } else { 1 };
            packed = values
                .iter()
                .fold(0u8, |p, v| p << width | v.unsigned_abs() as u8);
        }
        bits.take(len);
        packed
    }

    /// The leaf entry of the codeword `word` starts with.
    #[inline(always)]
    fn lookup(&self, word: u64) -> u32 {
        let mut index = (word >> (64 - self.width)) as usize;
        let mut used = self.width;
        loop {
            let entry = self.entries.get(index).copied().unwrap_or(LEAF | 1 << 16);
            if entry & LEAF != 0 {
                return entry;
            }
            let width = entry & 0xF;
            let offset = (entry >> 4) as usize;
            let next = if used >= 64 {
                0
            } else {
                (word << used) >> (64 - width)
            };
            index = offset + next as usize;
            used += width;
        }
    }
}

/// A codeword (with any sign bits), its length and its leaf's payload.
type Code = (u32, u32, u32);

/// Fills a table for `codes` (code, length, payload), all of whose first `depth` bits are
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
    for &(code, len, payload) in codes {
        if len <= end {
            // Every index whose first bits are the codeword's.
            let first = ((code << (end - len)) & ((1 << width) - 1)) as usize;
            let count = 1usize << (end - len);
            for slot in entries.iter_mut().skip(start + first).take(count) {
                *slot = LEAF | len << 16 | payload;
            }
        } else {
            let prefix = (code >> (len - end)) & ((1 << width) - 1);
            match longer.iter_mut().find(|(p, _)| *p == prefix) {
                Some((_, list)) => list.push((code, len, payload)),
                None => longer.push((prefix, vec![(code, len, payload)])),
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
            .map(|table| {
                table.map(|(codes, linbits)| (Book::new(codes, Kind::Pair), u32::from(linbits)))
            })
            .collect(),
        quads: [
            Book::new(&QUADS_0, Kind::Quad),
            Book::new(&QUADS_1, Kind::Quad),
        ],
    })
}

/// Reads a pair of values with `table` (and its linbits) into `out`.
#[inline(always)]
pub(crate) fn pair(bits: &mut Bits<'_>, table: &Book, linbits: u32, out: &mut [i32]) {
    bits.refill();
    let entry = table.lookup(bits.word());
    bits.take((entry >> 16) & 0xFF);
    if entry & SIGNED != 0 {
        for (slot, v) in out.iter_mut().zip([(entry >> 8) as u8, entry as u8]) {
            *slot = i32::from(v as i8);
        }
        return;
    }
    // A value of 15: linbits (if the table has them), then signs.
    for (slot, key) in out.iter_mut().zip([(entry as u8) >> 4, entry as u8 & 15]) {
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
#[inline(always)]
pub(crate) fn quad(bits: &mut Bits<'_>, book: &Book, out: &mut [i32]) {
    bits.refill();
    let entry = book.lookup(bits.word());
    bits.take((entry >> 16) & 0xFF);
    for (i, slot) in out.iter_mut().enumerate() {
        // Each nibble, sign-extended.
        *slot = ((entry << (16 + 4 * i)) as i32) >> 28;
    }
}

#[cfg(test)]
mod tests;
