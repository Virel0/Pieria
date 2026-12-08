//! Decoding the measured Huffman code books (`tables`) through lookup tables of two levels: the
//! first indexed by the next [`ROOT`] bits, and for codewords longer than that, a second table
//! under each first-level entry they share, indexed by the bits after. A spectral book's leaves
//! also carry its values and how many of them aren't zero, so that a band's lines come from one
//! lookup per codeword.

use std::sync::OnceLock;

use pieria_core::Error;

use crate::bits::Bits;
use crate::tables;

/// Bits the first level of each table looks at.
const ROOT: u32 = 9;
/// Marks a first-level entry that points at a second-level table.
const LINK: u64 = 0x80;
/// Where a leaf holds its symbol, or a link its second table's offset.
const SYMBOL: u32 = 12;
/// Where a leaf holds its payload: a spectral book's values, one byte each, the first lowest.
const PAYLOAD: u32 = 32;

/// One code book's lookup tables. A leaf entry holds, from the lowest bits up, its codeword's
/// length (5 bits), how many of its values aren't zero (bits 8 to 11), its symbol (its index
/// in the book, from bit [`SYMBOL`]) and its payload (from bit [`PAYLOAD`]); a link holds the
/// bits its second table looks at, [`LINK`], and that table's offset from bit [`SYMBOL`].
#[derive(Debug)]
pub(crate) struct Huffman {
    table: Vec<u64>,
    /// The longest codeword's length.
    longest: u32,
}

/// A spectral book's leaf: its codeword's length and its values.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Leaf {
    /// The codeword's length.
    pub(crate) len: u32,
    /// How many of the values aren't zero.
    pub(crate) nonzero: u32,
    /// The values, one signed byte each, the first lowest.
    pub(crate) values: u32,
}

impl Huffman {
    /// The tables for a book of `(codeword, length)` pairs, a complete prefix code
    /// (`tables` tests that each is).
    fn new(codes: &[(u32, u8)]) -> Self {
        Self::with_values(codes, &[])
    }

    /// The tables for a book of `(codeword, length)` pairs, each leaf carrying its symbol's
    /// values from `values` (none past its end).
    fn with_values(codes: &[(u32, u8)], values: &[[i8; 4]]) -> Self {
        let longest = codes.iter().map(|&(_, l)| u32::from(l)).max().unwrap_or(1);
        let root = ROOT.min(longest);
        let mut table = vec![0u64; 1 << root];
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
                let offset = table.len() as u64;
                table.resize(table.len() + (1 << bits), 0);
                if let Some(e) = table.get_mut(first) {
                    *e = offset << SYMBOL | LINK | u64::from(bits);
                }
            }
        }
        for (symbol, &(code, len)) in codes.iter().enumerate() {
            let len = u32::from(len);
            let v = values.get(symbol).copied().unwrap_or_default();
            let nonzero = v.iter().filter(|&&x| x != 0).count() as u64;
            let payload = u64::from(u32::from_le_bytes(v.map(|x| x as u8)));
            let leaf =
                payload << PAYLOAD | (symbol as u64) << SYMBOL | nonzero << 8 | u64::from(len);
            if len <= root {
                let start = (code << (root - len)) as usize;
                for e in table.iter_mut().skip(start).take(1 << (root - len)) {
                    *e = leaf;
                }
                continue;
            }
            let first = (code >> (len - root)) as usize;
            let link = table.get(first).copied().unwrap_or(0);
            let (offset, bits) = ((link >> SYMBOL) as usize, (link & 0x1F) as u32);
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

    /// The entry of the codeword at the top of `window`, the next 32 bits; zero for bits that
    /// start no codeword of the book.
    #[inline]
    fn entry(&self, window: u32) -> u64 {
        let root = ROOT.min(self.longest);
        let first = (window >> (32 - root)) as usize;
        let entry = self.table.get(first).copied().unwrap_or(0);
        if entry & LINK == 0 {
            return entry;
        }
        let sub = (entry & 0x1F) as u32;
        let index = ((window << root) >> (32 - sub)) as usize;
        self.table
            .get((entry >> SYMBOL) as usize + index)
            .copied()
            .unwrap_or(0)
    }

    /// Reads one codeword and gives its symbol.
    #[inline]
    pub(crate) fn read(&self, bits: &mut Bits<'_>) -> Result<usize, Error> {
        let entry = self.entry(bits.peek(32));
        let len = (entry & 0x1F) as usize;
        if len == 0 {
            return Err(bits.invalid("a codeword outside its book"));
        }
        bits.skip(len)?;
        Ok((entry >> SYMBOL & 0xF_FFFF) as usize)
    }

    /// The leaf of the spectral book's codeword at the top of `window`, the next 32 bits, if
    /// they start one.
    #[inline]
    pub(crate) fn leaf(&self, window: u32) -> Option<Leaf> {
        let entry = self.entry(window);
        let len = (entry & 0x1F) as u32;
        (len > 0).then_some(Leaf {
            len,
            nonzero: (entry >> 8 & 0xF) as u32,
            values: (entry >> PAYLOAD) as u32,
        })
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
            let values: Vec<_> = book.iter().map(|e| e.2).collect();
            (Huffman::with_values(&codes, &values), values)
        }
        fn pair(book: &[(u32, u8, [i8; 2])]) -> (Huffman, Vec<[i8; 4]>) {
            let codes: Vec<_> = book.iter().map(|&(c, l, _)| (c, l)).collect();
            let values: Vec<_> = book.iter().map(|&(_, _, [a, b])| [a, b, 0, 0]).collect();
            (Huffman::with_values(&codes, &values), values)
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
