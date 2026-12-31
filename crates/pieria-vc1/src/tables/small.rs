//! The short code tables clause 7 prints as bit strings: `TTMB` (tables 54 to 56), `TTBLK`
//! (62 to 64) and `SUBBLKPAT` (65 to 67), each for high, medium and low rate.

use crate::vlc::Vlc;

/// A transform type (clause 8.3.6.2.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Transform {
    /// One 8 × 8 transform.
    #[default]
    T8x8,
    /// Two transforms 8 wide and 4 high, top then bottom.
    T8x4,
    /// Two transforms 4 wide and 8 high, left then right.
    T4x8,
    /// Four 4 × 4 transforms.
    T4x4,
}

/// What a `TTMB` or `TTBLK` code says: the transform, the subblock pattern of an 8 × 4 or
/// 4 × 8 transform (bit 1 the top or left half, bit 0 the bottom or right), and for `TTMB`
/// whether it holds for the whole macroblock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TransformCode {
    pub(crate) transform: Transform,
    pub(crate) pattern: u8,
    pub(crate) macroblock: bool,
}

use Transform::{T4x4, T4x8, T8x4, T8x8};

/// The rows of tables 54 to 56 in order: every `TTMB` table lists these sixteen.
pub(crate) const TTMB_ROWS: [TransformCode; 16] = {
    const fn row(transform: Transform, pattern: u8, macroblock: bool) -> TransformCode {
        TransformCode {
            transform,
            pattern,
            macroblock,
        }
    }
    [
        row(T8x8, 0, false),
        row(T8x4, 1, false),
        row(T8x4, 2, false),
        row(T8x4, 3, false),
        row(T4x8, 1, false),
        row(T4x8, 2, false),
        row(T4x8, 3, false),
        row(T4x4, 0, false),
        row(T8x8, 0, true),
        row(T8x4, 1, true),
        row(T8x4, 2, true),
        row(T8x4, 3, true),
        row(T4x8, 1, true),
        row(T4x8, 2, true),
        row(T4x8, 3, true),
        row(T4x4, 0, true),
    ]
};

/// `TTBLK`'s symbols: the same eight transforms and patterns as [`TTMB_ROWS`]' first eight.
const TTBLK_HIGH: [(&str, usize); 8] = [
    ("00", 3),
    ("01", 6),
    ("11", 0),
    ("101", 7),
    ("10000", 2),
    ("10001", 1),
    ("10010", 4),
    ("10011", 5),
];
const TTBLK_MEDIUM: [(&str, usize); 8] = [
    ("11", 0),
    ("000", 4),
    ("001", 5),
    ("010", 7),
    ("011", 3),
    ("101", 6),
    ("1000", 1),
    ("1001", 2),
];
const TTBLK_LOW: [(&str, usize); 8] = [
    ("01", 0),
    ("000", 6),
    ("001", 7),
    ("100", 1),
    ("110", 4),
    ("111", 5),
    ("1010", 3),
    ("1011", 2),
];

const TTMB_HIGH: [&str; 16] = [
    "11",
    "101110",
    "1011111",
    "00",
    "10110",
    "10101",
    "01",
    "100",
    "10100",
    "1011110001",
    "101111001",
    "101111011",
    "101111000000",
    "101111000001",
    "10111100001",
    "101111010",
];
const TTMB_MEDIUM: [&str; 16] = [
    "110", "0110", "0011", "0111", "1111", "1110", "000", "010", "10", "0010100", "0010001",
    "001011", "001001", "00100001", "0010101", "00100000",
];
const TTMB_LOW: [&str; 16] = [
    "110",
    "000",
    "1110",
    "00101",
    "010",
    "011",
    "0011",
    "1111",
    "10",
    "0010000001",
    "00100001",
    "001001",
    "00100000001",
    "001000001",
    "0010001",
    "00100000000",
];

/// `SUBBLKPAT` codes with their patterns.
const SUBBLKPAT_HIGH: [(&str, usize); 15] = [
    ("1", 15),
    ("0000", 11),
    ("0001", 13),
    ("0010", 7),
    ("00110", 12),
    ("00111", 3),
    ("01000", 10),
    ("01001", 5),
    ("01010", 8),
    ("01011", 4),
    ("01100", 2),
    ("01110", 1),
    ("01111", 14),
    ("011010", 6),
    ("011011", 9),
];
const SUBBLKPAT_MEDIUM: [(&str, usize); 15] = [
    ("01", 15),
    ("000", 2),
    ("0011", 12),
    ("1000", 3),
    ("1001", 10),
    ("1010", 5),
    ("1101", 8),
    ("1110", 1),
    ("1111", 4),
    ("00100", 6),
    ("00101", 9),
    ("10110", 14),
    ("10111", 7),
    ("11000", 13),
    ("11001", 11),
];
const SUBBLKPAT_LOW: [(&str, usize); 15] = [
    ("010", 4),
    ("011", 8),
    ("101", 1),
    ("110", 2),
    ("0001", 12),
    ("0010", 3),
    ("0011", 10),
    ("1000", 5),
    ("1111", 15),
    ("00000", 6),
    ("00001", 9),
    ("10010", 14),
    ("10011", 13),
    ("11100", 7),
    ("11101", 11),
];

/// A table of `codes` written as bits, each with its symbol; symbols run from `first`.
fn table(codes: &[(&str, usize)], first: usize) -> Vlc {
    let mut values = vec![0u32; codes.len()];
    let mut lens = vec![0u8; codes.len()];
    for &(code, symbol) in codes {
        let value = code.bytes().fold(0, |v, b| (v << 1) | u32::from(b == b'1'));
        if let (Some(v), Some(l)) = (
            values.get_mut(symbol.wrapping_sub(first)),
            lens.get_mut(symbol.wrapping_sub(first)),
        ) {
            *v = value;
            *l = code.len() as u8;
        }
    }
    Vlc::new(&values, &lens)
}

/// A table of `codes` whose symbols are their places.
fn ordered(codes: &[&str]) -> Vlc {
    let with: Vec<(&str, usize)> = codes.iter().copied().zip(0..).collect();
    table(&with, 0)
}

/// `TTMB` for `PQUANT` below 5, 5 to 12, and above: symbols index [`TTMB_ROWS`].
pub(crate) fn ttmb() -> [Vlc; 3] {
    [
        ordered(&TTMB_HIGH),
        ordered(&TTMB_MEDIUM),
        ordered(&TTMB_LOW),
    ]
}

/// `TTBLK` likewise: symbols index [`TTMB_ROWS`]' first eight.
pub(crate) fn ttblk() -> [Vlc; 3] {
    [
        table(&TTBLK_HIGH, 0),
        table(&TTBLK_MEDIUM, 0),
        table(&TTBLK_LOW, 0),
    ]
}

/// `SUBBLKPAT` likewise: the symbol is the pattern less one.
pub(crate) fn subblkpat() -> [Vlc; 3] {
    [
        table(&SUBBLKPAT_HIGH, 1),
        table(&SUBBLKPAT_MEDIUM, 1),
        table(&SUBBLKPAT_LOW, 1),
    ]
}

/// The codeword of row `row` of the `TTMB` table of `rate`, as bits, for writing test streams.
#[cfg(test)]
pub(crate) fn ttmb_code(rate: usize, row: usize) -> &'static str {
    [TTMB_HIGH, TTMB_MEDIUM, TTMB_LOW][rate][row]
}

/// The codeword of the `TTBLK` table of `rate` whose meaning is row `row` of [`TTMB_ROWS`].
#[cfg(test)]
pub(crate) fn ttblk_code(rate: usize, row: usize) -> &'static str {
    let table = [TTBLK_HIGH, TTBLK_MEDIUM, TTBLK_LOW][rate];
    table.iter().find(|c| c.1 == row).unwrap().0
}

/// The codeword of pattern `pattern` (1 to 15) in the `SUBBLKPAT` table of `rate`.
#[cfg(test)]
pub(crate) fn subblkpat_code(rate: usize, pattern: usize) -> &'static str {
    let table = [SUBBLKPAT_HIGH, SUBBLKPAT_MEDIUM, SUBBLKPAT_LOW][rate];
    table.iter().find(|c| c.1 == pattern).unwrap().0
}
