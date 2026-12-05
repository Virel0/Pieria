//! Decoding the measured Huffman code books (`tables`) through lookup tables of two levels: the
//! first indexed by the next [`ROOT`] bits, and for codewords longer than that, a second table
//! under each first-level entry they share, indexed by the bits after.

use std::sync::OnceLock;

use pieria_core::Error;

use crate::bits::Bits;
use crate::tables;

/// Bits the first level of each table looks at.
const ROOT: u32 = 9;
/// Marks a first-level entry that points at a second-level table.
const LINK: u32 = 0x80;

/// One code book's lookup tables. A leaf entry holds the symbol (its index in the book) above
/// its codeword's length; a link holds its second table's offset above [`LINK`] and the bits
/// that table looks at.
#[derive(Debug)]
pub(crate) struct Huffman {
    table: Vec<u32>,
    /// The longest codeword's length.
    longest: u32,
}

impl Huffman {
    /// The tables for a book of `(codeword, length)` pairs, a complete prefix code
    /// (`tables` tests that each is).
    fn new(codes: &[(u32, u8)]) -> Self {
        let longest = codes.iter().map(|&(_, l)| u32::from(l)).max().unwrap_or(1);
        let root = ROOT.min(longest);
        let mut table = vec![0u32; 1 << root];
        // The longest codeword below each first-level entry, for its second table's size.
        let mut deepest = vec![0u32; 1 << root];
        for &(code, len) in codes {
            let len = u32::from(len);
            if len > root {
                let first = (code >> (len - root)) as usize;
                if let Some(d) = deepest.get_mut(first) {
                    *d = (*d).max(len - root);
                }
            }
        }
        for (first, &bits) in deepest.iter().enumerate() {
            if bits > 0 {
                let offset = table.len() as u32;
                table.resize(table.len() + (1 << bits), 0);
                if let Some(e) = table.get_mut(first) {
                    *e = offset << 8 | LINK | bits;
                }
            }
        }
        for (symbol, &(code, len)) in codes.iter().enumerate() {
            let len = u32::from(len);
            let leaf = (symbol as u32) << 8 | len;
            if len <= root {
                let start = (code << (root - len)) as usize;
                for e in table.iter_mut().skip(start).take(1 << (root - len)) {
                    *e = leaf;
                }
                continue;
            }
            let first = (code >> (len - root)) as usize;
            let link = table.get(first).copied().unwrap_or(0);
            let (offset, bits) = ((link >> 8) as usize, link & 0x1F);
            let rest = code & ((1 << (len - root)) - 1);
            let start = offset + ((rest << (bits - (len - root))) as usize);
            for e in table
                .iter_mut()
                .skip(start)
                .take(1 << (bits - (len - root)))
            {
                *e = leaf;
            }
        }
        Self { table, longest }
    }

    /// Reads one codeword and gives its symbol.
    #[inline]
    pub(crate) fn read(&self, bits: &mut Bits<'_>) -> Result<usize, Error> {
        let root = ROOT.min(self.longest);
        let ahead = bits.peek(self.longest);
        let first = (ahead >> (self.longest - root)) as usize;
        let mut entry = self.table.get(first).copied().unwrap_or(0);
        if entry & LINK != 0 {
            let sub = entry & 0x1F;
            let index = ((ahead >> (self.longest - root - sub)) & ((1 << sub) - 1)) as usize;
            entry = self
                .table
                .get((entry >> 8) as usize + index)
                .copied()
                .unwrap_or(0);
        }
        let len = entry & 0x1F;
        if len == 0 {
            return Err(bits.invalid("a codeword outside its book"));
        }
        bits.skip(len as usize)?;
        Ok((entry >> 8) as usize)
    }
}

/// Every book's tables, built once: spectral books 1 to 11 (index 0 is book 1) with their
/// values by symbol, four to a symbol (pairs fill the first two), then the scale factor book.
#[derive(Debug)]
pub(crate) struct Books {
    pub(crate) spectral: [(Huffman, Vec<[i8; 4]>); 11],
    pub(crate) scale_factors: Huffman,
}

/// The books' tables, built on first use.
pub(crate) fn books() -> &'static Books {
    static BOOKS: OnceLock<Books> = OnceLock::new();
    BOOKS.get_or_init(|| {
        fn quad(book: &[(u32, u8, [i8; 4])]) -> (Huffman, Vec<[i8; 4]>) {
            let codes: Vec<_> = book.iter().map(|&(c, l, _)| (c, l)).collect();
            (Huffman::new(&codes), book.iter().map(|e| e.2).collect())
        }
        fn pair(book: &[(u32, u8, [i8; 2])]) -> (Huffman, Vec<[i8; 4]>) {
            let codes: Vec<_> = book.iter().map(|&(c, l, _)| (c, l)).collect();
            let values = book.iter().map(|&(_, _, [a, b])| [a, b, 0, 0]).collect();
            (Huffman::new(&codes), values)
        }
        Books {
            spectral: [
                quad(&tables::BOOK_1),
                quad(&tables::BOOK_2),
                quad(&tables::BOOK_3),
                quad(&tables::BOOK_4),
                pair(&tables::BOOK_5),
                pair(&tables::BOOK_6),
                pair(&tables::BOOK_7),
                pair(&tables::BOOK_8),
                pair(&tables::BOOK_9),
                pair(&tables::BOOK_10),
                pair(&tables::BOOK_11),
            ],
            scale_factors: Huffman::new(
                &tables::SCALE_FACTORS
                    .iter()
                    .map(|&(c, l, _)| (c, l))
                    .collect::<Vec<_>>(),
            ),
        }
    })
}

/// The scale factor difference of symbol `symbol`.
pub(crate) fn scale_factor(symbol: usize) -> i32 {
    tables::SCALE_FACTORS
        .get(symbol)
        .map_or(0, |e| i32::from(e.2))
}

#[cfg(test)]
mod tests;
