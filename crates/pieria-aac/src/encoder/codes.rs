//! Writing quantized lines with the measured code books (`tables`, `docs/observations/aac-tables.md`),
//! run backwards: each book's codewords indexed by the values they set, sign bits after the
//! codeword for the unsigned books, and book 11's escapes for magnitudes of 16 and up.

use std::sync::OnceLock;

use super::writer::Writer;
use crate::tables;

/// The largest magnitude a value can have: an escape of eight ones (`tables::MAX_ESCAPE_ONES`).
pub(crate) const MOST: i32 = 8191;

/// One spectral book, for writing.
#[derive(Debug)]
pub(crate) struct Book {
    /// Codeword and length by the index of the values they set.
    codes: Vec<(u32, u8)>,
    /// Values a codeword sets: 4 or 2.
    pub(crate) dim: usize,
    /// Whether the values carry their signs in the codeword.
    signed: bool,
    /// The largest magnitude the book holds without an escape (16 is book 11's escape).
    pub(crate) largest: i32,
    /// The length of the codeword of zeros.
    zero: u32,
}

impl Book {
    fn new<const D: usize>(entries: &[(u32, u8, [i8; D])], signed: bool, largest: i32) -> Self {
        let mut book = Self {
            codes: Vec::new(),
            dim: D,
            signed,
            largest,
            zero: 0,
        };
        let size = book.base().pow(D as u32);
        book.codes = vec![(0, 0); size];
        for &(code, len, values) in entries {
            let at = book.index(&values.map(i32::from));
            if let Some(slot) = book.codes.get_mut(at) {
                *slot = (code, len);
            }
        }
        let zeros = [0; D];
        book.zero = u32::from(book.codes.get(book.index(&zeros)).map_or(0, |c| c.1));
        book
    }

    /// The bits of `n` lines of zeros.
    #[inline]
    pub(crate) fn zeros(&self, n: usize) -> u32 {
        self.zero * (n / self.dim) as u32
    }

    /// How many values each place takes.
    fn base(&self) -> usize {
        if self.signed {
            2 * self.largest as usize + 1
        } else {
            self.largest as usize + 1
        }
    }

    /// The codeword index of `values` (magnitudes for an unsigned book, an escape as 16).
    #[inline]
    fn index(&self, values: &[i32]) -> usize {
        let base = self.base();
        values.iter().fold(0, |at, &v| {
            let v = if self.signed {
                v + self.largest
            } else {
                v.abs().min(self.largest)
            };
            at * base + v as usize
        })
    }

    /// The bits of `lines` (a whole number of codewords) in this book.
    #[inline]
    pub(crate) fn bits(&self, lines: &[i32]) -> u32 {
        let mut total = 0u32;
        for chunk in lines.chunks(self.dim) {
            let len = self.codes.get(self.index(chunk)).map_or(0, |c| c.1);
            total += u32::from(len);
            if !self.signed {
                for &v in chunk {
                    total += u32::from(v != 0) + escape_bits(self.largest, v);
                }
            }
        }
        total
    }

    /// Writes `lines` in this book.
    pub(crate) fn write(&self, w: &mut Writer, lines: &[i32]) {
        for chunk in lines.chunks(self.dim) {
            let (code, len) = self.codes.get(self.index(chunk)).copied().unwrap_or((0, 0));
            w.put(code, u32::from(len));
            if self.signed {
                continue;
            }
            for &v in chunk.iter().filter(|&&v| v != 0) {
                w.put(u32::from(v < 0), 1);
            }
            if self.largest == 16 {
                for &v in chunk.iter().filter(|&&v| v.abs() >= 16) {
                    write_escape(w, v.unsigned_abs());
                }
            }
        }
    }
}

/// The escape's bits for `v` in a book whose largest value is `largest`: none below 16.
#[inline]
fn escape_bits(largest: i32, v: i32) -> u32 {
    let m = v.unsigned_abs();
    if largest < 16 || m < 16 {
        return 0;
    }
    // N ones, a zero and N + 4 bits, N = floor(log2 m) - 4.
    let n = 31 - m.leading_zeros() - 4;
    2 * n + 5
}

/// Writes the escape for magnitude `m` (16 to 8191): N ones, a zero, then m - 2^(N + 4) in
/// N + 4 bits.
fn write_escape(w: &mut Writer, m: u32) {
    let n = (31 - m.leading_zeros()).saturating_sub(4);
    w.put((1 << n) - 1, n);
    w.put(0, 1);
    w.put(m - (1 << (n + 4)), n + 4);
}

/// The eleven spectral books, book b at b - 1.
pub(crate) fn books() -> &'static [Book; 11] {
    static BOOKS: OnceLock<[Book; 11]> = OnceLock::new();
    BOOKS.get_or_init(|| {
        [
            Book::new(&tables::BOOK_1, true, 1),
            Book::new(&tables::BOOK_2, true, 1),
            Book::new(&tables::BOOK_3, false, 2),
            Book::new(&tables::BOOK_4, false, 2),
            Book::new(&tables::BOOK_5, true, 4),
            Book::new(&tables::BOOK_6, true, 4),
            Book::new(&tables::BOOK_7, false, 7),
            Book::new(&tables::BOOK_8, false, 7),
            Book::new(&tables::BOOK_9, false, 12),
            Book::new(&tables::BOOK_10, false, 12),
            Book::new(&tables::BOOK_11, false, 16),
        ]
    })
}

/// Spectral book `b` (1 to 11).
pub(crate) fn book(b: u8) -> Option<&'static Book> {
    books().get(usize::from(b).checked_sub(1)?)
}

/// The first book (of a pair) that holds magnitudes up to `most`; 0 for none, 11 past 12.
pub(crate) fn first_book(most: i32) -> u8 {
    match most {
        0 => 0,
        1 => 1,
        2 => 3,
        3..=4 => 5,
        5..=7 => 7,
        8..=12 => 9,
        _ => 11,
    }
}

/// The scale factor book's codeword and length for each difference, -60 to 60.
fn scale_codes() -> &'static [(u32, u8); 121] {
    static CODES: OnceLock<[(u32, u8); 121]> = OnceLock::new();
    CODES.get_or_init(|| {
        let mut out = [(0, 0); 121];
        for &(code, len, d) in &tables::SCALE_FACTORS {
            if let Some(slot) = out.get_mut((i32::from(d) + 60) as usize) {
                *slot = (code, len);
            }
        }
        out
    })
}

/// The bits of scale factor difference `d` (-60 to 60).
#[inline]
pub(crate) fn scale_bits(d: i32) -> u32 {
    let at = (d.clamp(-60, 60) + 60) as usize;
    u32::from(scale_codes().get(at).map_or(0, |c| c.1))
}

/// Writes scale factor difference `d` (-60 to 60).
pub(crate) fn write_scale(w: &mut Writer, d: i32) {
    let at = (d.clamp(-60, 60) + 60) as usize;
    let (code, len) = scale_codes().get(at).copied().unwrap_or((0, 0));
    w.put(code, u32::from(len));
}

#[cfg(test)]
mod tests;
