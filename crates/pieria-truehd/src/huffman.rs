//! The three Huffman codebooks a channel's residuals may be coded with. Dolby's description
//! doesn't give them; they were read out of ffmpeg's decoder as a black box, by decoding blocks
//! that repeat one bit pattern as a channel's codes, for every pattern of 1 to 10 bits
//! (`docs/observations/truehd-decoding.md`, "Huffman codebooks"). Every code is at most 9 bits
//! long, and two 9-bit patterns, `000000000` and `010000000`, are codes of no book: they are
//! refused.

/// The longest code.
pub(crate) const MAX_LEN: u32 = 9;

/// Book 1's codes: values −9 to 8.
const BOOK1: [(i8, &str); 18] = [
    (-9, "000000001"),
    (-8, "00000001"),
    (-7, "0000001"),
    (-6, "000001"),
    (-5, "00001"),
    (-4, "0001"),
    (-3, "001"),
    (-2, "100"),
    (-1, "101"),
    (0, "110"),
    (1, "111"),
    (2, "011"),
    (3, "0101"),
    (4, "01001"),
    (5, "010001"),
    (6, "0100001"),
    (7, "01000001"),
    (8, "010000001"),
];

/// Book 2's codes: values −8 to 7.
const BOOK2: [(i8, &str); 16] = [
    (-8, "000000001"),
    (-7, "00000001"),
    (-6, "0000001"),
    (-5, "000001"),
    (-4, "00001"),
    (-3, "0001"),
    (-2, "001"),
    (-1, "10"),
    (0, "11"),
    (1, "011"),
    (2, "0101"),
    (3, "01001"),
    (4, "010001"),
    (5, "0100001"),
    (6, "01000001"),
    (7, "010000001"),
];

/// Book 3's codes: values −7 to 7.
const BOOK3: [(i8, &str); 15] = [
    (-7, "000000001"),
    (-6, "00000001"),
    (-5, "0000001"),
    (-4, "000001"),
    (-3, "00001"),
    (-2, "0001"),
    (-1, "001"),
    (0, "1"),
    (1, "011"),
    (2, "0101"),
    (3, "01001"),
    (4, "010001"),
    (5, "0100001"),
    (6, "01000001"),
    (7, "010000001"),
];

/// Each book's lookup table, by the next 9 bits: the code's length in the low 4 bits and its
/// value above them, or 0 for a pattern no code starts.
const TABLES: [[i16; 512]; 3] = [table(&BOOK1), table(&BOOK2), table(&BOOK3)];

/// The value and length of the code of book `book` (1 to 3) at the top of `window`, or `None`
/// for a pattern that isn't one.
#[inline(always)]
pub(crate) fn decode(book: u8, window: u64) -> Option<(i32, u32)> {
    let table = TABLES.get(usize::from(book).wrapping_sub(1))?;
    let entry = *table.get((window >> (64 - MAX_LEN)) as usize)?;
    let len = (entry & 0x0F) as u32;
    (len != 0).then_some((i32::from(entry >> 4), len))
}

/// The lookup table of `codes`.
#[allow(
    clippy::indexing_slicing,
    reason = "a const fn can't use get; every index is checked against the length it indexes"
)]
const fn table(codes: &[(i8, &str)]) -> [i16; 512] {
    let mut table = [0i16; 512];
    let mut i = 0;
    while i < codes.len() {
        let (value, code) = codes[i];
        let bits = code.as_bytes();
        let mut prefix = 0usize;
        let mut b = 0;
        while b < bits.len() {
            prefix = (prefix << 1) | (bits[b] - b'0') as usize;
            b += 1;
        }
        let free = MAX_LEN as usize - bits.len();
        let mut rest = 0;
        while rest < 1 << free {
            table[(prefix << free) | rest] = ((value as i16) << 4) | bits.len() as i16;
            rest += 1;
        }
        i += 1;
    }
    table
}

#[cfg(test)]
mod tests;
