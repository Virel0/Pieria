//! CAVLC's code tables (ITU-T H.264, 9.2): `coeff_token` (table 9-5), `total_zeros` (tables 9-7
//! to 9-9) and `run_before` (table 9-10), copied from the specification code for code, and
//! the lookup tables built from them when compiling.
//!
//! Every code in them is some zeros, a one, and at most four bits more, or seven zeros alone.
//! So a code is found from its count of leading zeros and the four bits after the first one:
//! [`Lut`] holds an entry for each of those, with the code's length and values.

/// A code's length in bits (0 where no code starts so) and its two values. Four bytes with
/// its alignment, so that an entry is read from a table in one load.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(align(4))]
pub(crate) struct Vlc {
    pub(crate) len: u8,
    pub(crate) a: u8,
    pub(crate) b: u8,
}

/// Entries by leading zeros (0 to 16) and the four bits after the first one.
pub(crate) type Lut = [[Vlc; 16]; 17];

const NONE: Vlc = Vlc { len: 0, a: 0, b: 0 };

/// The lookup table of `codes`, each a code's bits and its two values. It runs when compiling,
/// where an index out of range stops the build.
#[allow(
    clippy::indexing_slicing,
    reason = "a const fn can't use get; the indices run over the codes and the table"
)]
pub(crate) const fn build(codes: &[(&str, u8, u8)]) -> Lut {
    let mut lut = [[NONE; 16]; 17];
    let mut c = 0;
    while c < codes.len() {
        let (code, a, b) = codes[c];
        let bits = code.as_bytes();
        let len = bits.len();
        let mut zeros = 0;
        while zeros < len && bits[zeros] == b'0' {
            zeros += 1;
        }
        let entry = Vlc {
            len: len as u8,
            a,
            b,
        };
        if zeros == len {
            // All zeros: whatever follows.
            let mut z = zeros;
            while z <= 16 {
                let mut n = 0;
                while n < 16 {
                    lut[z][n] = entry;
                    n += 1;
                }
                z += 1;
            }
        } else {
            let suffix_len = len - zeros - 1;
            let mut suffix = 0;
            let mut i = zeros + 1;
            while i < len {
                suffix = suffix * 2 + (bits[i] - b'0') as usize;
                i += 1;
            }
            let free = 4 - suffix_len;
            let mut n = 0;
            while n < (1 << free) {
                lut[zeros][(suffix << free) | n] = entry;
                n += 1;
            }
        }
        c += 1;
    }
    lut
}

/// The codes of `lut` of eight bits at most, each at every eight bits that start with it
/// (length 0 where the eight bits start a longer code, or none): most codes read are short,
/// and the next eight bits of the data find such a one with no count of their leading zeros.
#[allow(
    clippy::indexing_slicing,
    reason = "a const fn can't use get; the indices run over the patterns and the table"
)]
pub(crate) const fn by_eight_bits(lut: &Lut) -> [Vlc; 256] {
    let mut out = [NONE; 256];
    let mut p = 0usize;
    while p < 256 {
        // The zeros before the first one of the eight bits, and the bits after it as the
        // first of the four a `Lut` takes; a code within the eight bits has no bit past them,
        // so the zeros standing for those change nothing of which code it is.
        let zeros = (p as u8).leading_zeros() as usize;
        let after = ((p << (zeros + 1)) & 0xFF) >> 4;
        let e = lut[zeros][after];
        if e.len <= 8 {
            out[p] = e;
        }
        p += 1;
    }
    out
}

/// [`COEFF_TOKEN`]'s codes of eight bits at most, by the next eight bits ([`by_eight_bits`]).
#[allow(
    clippy::indexing_slicing,
    reason = "worked out at compile time, where an index past a table stops the build"
)]
pub(crate) static SHORT_COEFF_TOKEN: [[Vlc; 256]; 4] = {
    let mut all = [[NONE; 256]; 4];
    let mut t = 0;
    while t < 4 {
        all[t] = by_eight_bits(&COEFF_TOKEN[t]);
        t += 1;
    }
    all
};

/// `coeff_token` for 0 ≤ nC < 2, 2 ≤ nC < 4 and 4 ≤ nC < 8, then for nC = −1 (chroma DC of
/// 4:2:0): each code with `TrailingOnes` and `TotalCoeff`.
pub(crate) static COEFF_TOKEN: [Lut; 4] = [
    build(&[
        ("1", 0, 0),
        ("000101", 0, 1),
        ("01", 1, 1),
        ("00000111", 0, 2),
        ("000100", 1, 2),
        ("001", 2, 2),
        ("000000111", 0, 3),
        ("00000110", 1, 3),
        ("0000101", 2, 3),
        ("00011", 3, 3),
        ("0000000111", 0, 4),
        ("000000110", 1, 4),
        ("00000101", 2, 4),
        ("000011", 3, 4),
        ("00000000111", 0, 5),
        ("0000000110", 1, 5),
        ("000000101", 2, 5),
        ("0000100", 3, 5),
        ("0000000001111", 0, 6),
        ("00000000110", 1, 6),
        ("0000000101", 2, 6),
        ("00000100", 3, 6),
        ("0000000001011", 0, 7),
        ("0000000001110", 1, 7),
        ("00000000101", 2, 7),
        ("000000100", 3, 7),
        ("0000000001000", 0, 8),
        ("0000000001010", 1, 8),
        ("0000000001101", 2, 8),
        ("0000000100", 3, 8),
        ("00000000001111", 0, 9),
        ("00000000001110", 1, 9),
        ("0000000001001", 2, 9),
        ("00000000100", 3, 9),
        ("00000000001011", 0, 10),
        ("00000000001010", 1, 10),
        ("00000000001101", 2, 10),
        ("0000000001100", 3, 10),
        ("000000000001111", 0, 11),
        ("000000000001110", 1, 11),
        ("00000000001001", 2, 11),
        ("00000000001100", 3, 11),
        ("000000000001011", 0, 12),
        ("000000000001010", 1, 12),
        ("000000000001101", 2, 12),
        ("00000000001000", 3, 12),
        ("0000000000001111", 0, 13),
        ("000000000000001", 1, 13),
        ("000000000001001", 2, 13),
        ("000000000001100", 3, 13),
        ("0000000000001011", 0, 14),
        ("0000000000001110", 1, 14),
        ("0000000000001101", 2, 14),
        ("000000000001000", 3, 14),
        ("0000000000000111", 0, 15),
        ("0000000000001010", 1, 15),
        ("0000000000001001", 2, 15),
        ("0000000000001100", 3, 15),
        ("0000000000000100", 0, 16),
        ("0000000000000110", 1, 16),
        ("0000000000000101", 2, 16),
        ("0000000000001000", 3, 16),
    ]),
    build(&[
        ("11", 0, 0),
        ("001011", 0, 1),
        ("10", 1, 1),
        ("000111", 0, 2),
        ("00111", 1, 2),
        ("011", 2, 2),
        ("0000111", 0, 3),
        ("001010", 1, 3),
        ("001001", 2, 3),
        ("0101", 3, 3),
        ("00000111", 0, 4),
        ("000110", 1, 4),
        ("000101", 2, 4),
        ("0100", 3, 4),
        ("00000100", 0, 5),
        ("0000110", 1, 5),
        ("0000101", 2, 5),
        ("00110", 3, 5),
        ("000000111", 0, 6),
        ("00000110", 1, 6),
        ("00000101", 2, 6),
        ("001000", 3, 6),
        ("00000001111", 0, 7),
        ("000000110", 1, 7),
        ("000000101", 2, 7),
        ("000100", 3, 7),
        ("00000001011", 0, 8),
        ("00000001110", 1, 8),
        ("00000001101", 2, 8),
        ("0000100", 3, 8),
        ("000000001111", 0, 9),
        ("00000001010", 1, 9),
        ("00000001001", 2, 9),
        ("000000100", 3, 9),
        ("000000001011", 0, 10),
        ("000000001110", 1, 10),
        ("000000001101", 2, 10),
        ("00000001100", 3, 10),
        ("000000001000", 0, 11),
        ("000000001010", 1, 11),
        ("000000001001", 2, 11),
        ("00000001000", 3, 11),
        ("0000000001111", 0, 12),
        ("0000000001110", 1, 12),
        ("0000000001101", 2, 12),
        ("000000001100", 3, 12),
        ("0000000001011", 0, 13),
        ("0000000001010", 1, 13),
        ("0000000001001", 2, 13),
        ("0000000001100", 3, 13),
        ("0000000000111", 0, 14),
        ("00000000001011", 1, 14),
        ("0000000000110", 2, 14),
        ("0000000001000", 3, 14),
        ("00000000001001", 0, 15),
        ("00000000001000", 1, 15),
        ("00000000001010", 2, 15),
        ("0000000000001", 3, 15),
        ("00000000000111", 0, 16),
        ("00000000000110", 1, 16),
        ("00000000000101", 2, 16),
        ("00000000000100", 3, 16),
    ]),
    build(&[
        ("1111", 0, 0),
        ("001111", 0, 1),
        ("1110", 1, 1),
        ("001011", 0, 2),
        ("01111", 1, 2),
        ("1101", 2, 2),
        ("001000", 0, 3),
        ("01100", 1, 3),
        ("01110", 2, 3),
        ("1100", 3, 3),
        ("0001111", 0, 4),
        ("01010", 1, 4),
        ("01011", 2, 4),
        ("1011", 3, 4),
        ("0001011", 0, 5),
        ("01000", 1, 5),
        ("01001", 2, 5),
        ("1010", 3, 5),
        ("0001001", 0, 6),
        ("001110", 1, 6),
        ("001101", 2, 6),
        ("1001", 3, 6),
        ("0001000", 0, 7),
        ("001010", 1, 7),
        ("001001", 2, 7),
        ("1000", 3, 7),
        ("00001111", 0, 8),
        ("0001110", 1, 8),
        ("0001101", 2, 8),
        ("01101", 3, 8),
        ("00001011", 0, 9),
        ("00001110", 1, 9),
        ("0001010", 2, 9),
        ("001100", 3, 9),
        ("000001111", 0, 10),
        ("00001010", 1, 10),
        ("00001101", 2, 10),
        ("0001100", 3, 10),
        ("000001011", 0, 11),
        ("000001110", 1, 11),
        ("00001001", 2, 11),
        ("00001100", 3, 11),
        ("000001000", 0, 12),
        ("000001010", 1, 12),
        ("000001101", 2, 12),
        ("00001000", 3, 12),
        ("0000001101", 0, 13),
        ("000000111", 1, 13),
        ("000001001", 2, 13),
        ("000001100", 3, 13),
        ("0000001001", 0, 14),
        ("0000001100", 1, 14),
        ("0000001011", 2, 14),
        ("0000001010", 3, 14),
        ("0000000101", 0, 15),
        ("0000001000", 1, 15),
        ("0000000111", 2, 15),
        ("0000000110", 3, 15),
        ("0000000001", 0, 16),
        ("0000000100", 1, 16),
        ("0000000011", 2, 16),
        ("0000000010", 3, 16),
    ]),
    build(&[
        ("01", 0, 0),
        ("000111", 0, 1),
        ("1", 1, 1),
        ("000100", 0, 2),
        ("000110", 1, 2),
        ("001", 2, 2),
        ("000011", 0, 3),
        ("0000011", 1, 3),
        ("0000010", 2, 3),
        ("000101", 3, 3),
        ("000010", 0, 4),
        ("00000011", 1, 4),
        ("00000010", 2, 4),
        ("0000000", 3, 4),
    ]),
];

#[cfg(test)]
mod tests;
