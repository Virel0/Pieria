//! TrueHD's three Huffman codebooks. No free document gives them: each was read out of
//! ffmpeg's decoder, run as a black box, by decoding crafted blocks that repeat one bit pattern
//! eight times and keeping the shortest patterns that decode to eight equal values
//! (`docs/observations/truehd-decoding.md`). Every code is at most 9 bits long; the two 9-bit
//! patterns missing from each book (`000000000` and `010000000`) decode to nothing.

/// The longest code.
pub(crate) const MAX_CODE: u32 = 9;

/// A codebook's codes: (length, bits, value).
type Book = [(u8, u16, i8)];

/// Codebook 1: values −9 to 8.
const BOOK_1: &Book = &[
    (9, 0b0_0000_0001, -9),
    (8, 0b0000_0001, -8),
    (7, 0b000_0001, -7),
    (6, 0b00_0001, -6),
    (5, 0b0_0001, -5),
    (4, 0b0001, -4),
    (3, 0b001, -3),
    (3, 0b100, -2),
    (3, 0b101, -1),
    (3, 0b110, 0),
    (3, 0b111, 1),
    (3, 0b011, 2),
    (4, 0b0101, 3),
    (5, 0b0_1001, 4),
    (6, 0b01_0001, 5),
    (7, 0b010_0001, 6),
    (8, 0b0100_0001, 7),
    (9, 0b0_1000_0001, 8),
];

/// Codebook 2: values −8 to 7.
const BOOK_2: &Book = &[
    (9, 0b0_0000_0001, -8),
    (8, 0b0000_0001, -7),
    (7, 0b000_0001, -6),
    (6, 0b00_0001, -5),
    (5, 0b0_0001, -4),
    (4, 0b0001, -3),
    (3, 0b001, -2),
    (2, 0b10, -1),
    (2, 0b11, 0),
    (3, 0b011, 1),
    (4, 0b0101, 2),
    (5, 0b0_1001, 3),
    (6, 0b01_0001, 4),
    (7, 0b010_0001, 5),
    (8, 0b0100_0001, 6),
    (9, 0b0_1000_0001, 7),
];

/// Codebook 3: values −7 to 7.
const BOOK_3: &Book = &[
    (9, 0b0_0000_0001, -7),
    (8, 0b0000_0001, -6),
    (7, 0b000_0001, -5),
    (6, 0b00_0001, -4),
    (5, 0b0_0001, -3),
    (4, 0b0001, -2),
    (3, 0b001, -1),
    (1, 0b1, 0),
    (3, 0b011, 1),
    (4, 0b0101, 2),
    (5, 0b0_1001, 3),
    (6, 0b01_0001, 4),
    (7, 0b010_0001, 5),
    (8, 0b0100_0001, 6),
    (9, 0b0_1000_0001, 7),
];

/// For each codebook, what the next 9 bits decode to: the value and the code's length, a length
/// of 0 for bits that start no code.
pub(crate) static LOOKUP: [[(i8, u8); 512]; 3] = [lookup(BOOK_1), lookup(BOOK_2), lookup(BOOK_3)];

#[allow(
    clippy::indexing_slicing,
    reason = "a const fn can't use get; every code is at most 9 bits, so its entries lie in 512"
)]
const fn lookup(book: &Book) -> [(i8, u8); 512] {
    let mut table = [(0i8, 0u8); 512];
    let mut i = 0;
    while i < book.len() {
        let (len, bits, value) = book[i];
        let spare = MAX_CODE - len as u32;
        let first = (bits as usize) << spare;
        let mut j = 0;
        while j < 1 << spare {
            table[first + j] = (value, len);
            j += 1;
        }
        i += 1;
    }
    table
}

#[cfg(test)]
mod tests;
