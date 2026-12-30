// Ported from libmpcdec, Copyright (c) 2005-2009, The Musepack Development Team, under the
// 3-clause BSD licence in this crate's LICENSE-MUSEPACK.
//! Codebooks as the frames are read with: a table of the codewords' first bits, and the rows
//! themselves for longer codewords.

use std::sync::OnceLock;

use crate::bits::{Bits, Ways, ways};

mod sv7;
mod sv8;

/// The lowest 16 bits that start with a codeword, or with one of a length; that length; and the
/// codeword's value, or where in the symbols it is.
type Row = (u16, u8, i8);

/// How many bits the first table takes.
const FIRST: u32 = 9;

/// One codebook.
pub(crate) struct Book {
    /// By a codeword's first bits, its length and value; a length of 0 leaves it to the rows.
    first: [(u8, i8); 1 << FIRST],
    rows: &'static [Row],
    /// A canonical codebook's symbols; empty where rows have the values themselves.
    symbols: &'static [i8],
}

impl Book {
    fn new(rows: &'static [Row], symbols: &'static [i8]) -> Self {
        let mut book = Self {
            first: [(0, 0); 1 << FIRST],
            rows,
            symbols,
        };
        for index in 0..1u16 << FIRST {
            let (len, value) = book.search(index << (16 - FIRST));
            if u32::from(len) <= FIRST
                && let Some(entry) = book.first.get_mut(usize::from(index))
            {
                *entry = (len, value);
            }
        }
        book
    }

    /// The length and value of the codeword that starts `bits`.
    fn search(&self, bits: u16) -> (u8, i8) {
        let Some(&(_, len, value)) = self.rows.iter().find(|(lowest, ..)| bits >= *lowest) else {
            return (1, 0);
        };
        if self.symbols.is_empty() {
            return (len, value);
        }
        // Counted in eight bits, as one book has more places than fit in seven.
        let place = value
            .cast_unsigned()
            .wrapping_sub((bits >> (16 - len)) as u8);
        let symbol = self.symbols.get(usize::from(place));
        (len, symbol.copied().unwrap_or(0))
    }

    /// Reads a codeword's value.
    #[inline(always)]
    pub(crate) fn read(&self, bits: &mut Bits<'_>) -> i32 {
        let next = bits.peek16();
        let entry = self.first.get(usize::from(next >> (16 - FIRST)));
        let (len, value) = match entry {
            Some(&entry) if entry.0 != 0 => entry,
            _ => self.search(next),
        };
        bits.take(len.into());
        value.into()
    }
}

/// Stream version 7's codebooks.
pub(crate) struct Sv7 {
    pub(crate) header: Book,
    pub(crate) shared: Book,
    pub(crate) scale: Book,
    /// For quantizers 1 to 7, both of each.
    pub(crate) samples: [[Book; 2]; 7],
}

pub(crate) fn sv7() -> &'static Sv7 {
    static BOOKS: OnceLock<Sv7> = OnceLock::new();
    let two = |a, b| [Book::new(a, &[]), Book::new(b, &[])];
    BOOKS.get_or_init(|| Sv7 {
        header: Book::new(&sv7::HEADER, &[]),
        shared: Book::new(&sv7::SHARED, &[]),
        scale: Book::new(&sv7::SCALE, &[]),
        samples: [
            two(&sv7::Q1_A, &sv7::Q1_B),
            two(&sv7::Q2_A, &sv7::Q2_B),
            two(&sv7::Q3_A, &sv7::Q3_B),
            two(&sv7::Q4_A, &sv7::Q4_B),
            two(&sv7::Q5_A, &sv7::Q5_B),
            two(&sv7::Q6_A, &sv7::Q6_B),
            two(&sv7::Q7_A, &sv7::Q7_B),
        ],
    })
}

/// Stream version 8's codebooks.
pub(crate) struct Sv8 {
    pub(crate) bands: Book,
    /// After a quantizer of 2 or below, and after a finer one.
    pub(crate) quantizer: [Book; 2],
    /// For one channel, and for both.
    pub(crate) shared: [Book; 2],
    /// Within a frame, and from the frame before.
    pub(crate) scale: [Book; 2],
    pub(crate) q1: Book,
    /// After small samples, and after large ones.
    pub(crate) q2: [Book; 2],
    /// Quantizers 3 and 4.
    pub(crate) pairs: [Book; 2],
    /// Quantizers 5 to 8, each after small samples and after large ones.
    pub(crate) singles: [[Book; 2]; 4],
    pub(crate) q9_up: Book,
    pub(crate) ways: Ways,
}

pub(crate) fn sv8() -> &'static Sv8 {
    static BOOKS: OnceLock<Sv8> = OnceLock::new();
    BOOKS.get_or_init(|| Sv8 {
        bands: canonical(&sv8::BANDS),
        quantizer: [canonical(&sv8::RES_LOW), canonical(&sv8::RES_HIGH)],
        shared: [canonical(&sv8::SHARED_ONE), canonical(&sv8::SHARED_TWO)],
        scale: [canonical(&sv8::SCALE_WITHIN), canonical(&sv8::SCALE_FIRST)],
        q1: canonical(&sv8::Q1),
        q2: [canonical(&sv8::Q2_LOW), canonical(&sv8::Q2_HIGH)],
        pairs: [canonical(&sv8::Q3), canonical(&sv8::Q4)],
        singles: [
            [canonical(&sv8::Q5_LOW), canonical(&sv8::Q5_HIGH)],
            [canonical(&sv8::Q6_LOW), canonical(&sv8::Q6_HIGH)],
            [canonical(&sv8::Q7_LOW), canonical(&sv8::Q7_HIGH)],
            [canonical(&sv8::Q8_LOW), canonical(&sv8::Q8_HIGH)],
        ],
        q9_up: canonical(&sv8::Q9_UP),
        ways: ways(),
    })
}

fn canonical<const R: usize, const S: usize>(book: &'static ([Row; R], [i8; S])) -> Book {
    Book::new(&book.0, &book.1)
}

/// The middle step of each quantizer from 0 to 17, which its samples are counted from.
#[rustfmt::skip]
pub(crate) const MIDDLE: [i32; 18] = [
    0, 1, 2, 3, 4, 7, 15, 31, 63, 127, 255, 511, 1023, 2047, 4095, 8191, 16383, 32767,
];

#[cfg(test)]
mod tests;
