//! CAVLC's `total_zeros` (tables 9-7, 9-8 and 9-9a) and `run_before` (table 9-10), copied from
//! ITU-T H.264 code for code, as lookup tables (see [`super::tables`]): each entry's first value
//! is the syntax element's.

use super::tables::{Lut, Vlc, build};

/// `total_zeros` of 4x4 blocks, by `tzVlcIndex` (the block's `TotalCoeff`) from 1 to 15.
pub(crate) static TOTAL_ZEROS: [Lut; 15] = [
    build(&[
        ("1", 0, 0),
        ("011", 1, 0),
        ("010", 2, 0),
        ("0011", 3, 0),
        ("0010", 4, 0),
        ("00011", 5, 0),
        ("00010", 6, 0),
        ("000011", 7, 0),
        ("000010", 8, 0),
        ("0000011", 9, 0),
        ("0000010", 10, 0),
        ("00000011", 11, 0),
        ("00000010", 12, 0),
        ("000000011", 13, 0),
        ("000000010", 14, 0),
        ("000000001", 15, 0),
    ]),
    build(&[
        ("111", 0, 0),
        ("110", 1, 0),
        ("101", 2, 0),
        ("100", 3, 0),
        ("011", 4, 0),
        ("0101", 5, 0),
        ("0100", 6, 0),
        ("0011", 7, 0),
        ("0010", 8, 0),
        ("00011", 9, 0),
        ("00010", 10, 0),
        ("000011", 11, 0),
        ("000010", 12, 0),
        ("000001", 13, 0),
        ("000000", 14, 0),
    ]),
    build(&[
        ("0101", 0, 0),
        ("111", 1, 0),
        ("110", 2, 0),
        ("101", 3, 0),
        ("0100", 4, 0),
        ("0011", 5, 0),
        ("100", 6, 0),
        ("011", 7, 0),
        ("0010", 8, 0),
        ("00011", 9, 0),
        ("00010", 10, 0),
        ("000001", 11, 0),
        ("00001", 12, 0),
        ("000000", 13, 0),
    ]),
    build(&[
        ("00011", 0, 0),
        ("111", 1, 0),
        ("0101", 2, 0),
        ("0100", 3, 0),
        ("110", 4, 0),
        ("101", 5, 0),
        ("100", 6, 0),
        ("0011", 7, 0),
        ("011", 8, 0),
        ("0010", 9, 0),
        ("00010", 10, 0),
        ("00001", 11, 0),
        ("00000", 12, 0),
    ]),
    build(&[
        ("0101", 0, 0),
        ("0100", 1, 0),
        ("0011", 2, 0),
        ("111", 3, 0),
        ("110", 4, 0),
        ("101", 5, 0),
        ("100", 6, 0),
        ("011", 7, 0),
        ("0010", 8, 0),
        ("00001", 9, 0),
        ("0001", 10, 0),
        ("00000", 11, 0),
    ]),
    build(&[
        ("000001", 0, 0),
        ("00001", 1, 0),
        ("111", 2, 0),
        ("110", 3, 0),
        ("101", 4, 0),
        ("100", 5, 0),
        ("011", 6, 0),
        ("010", 7, 0),
        ("0001", 8, 0),
        ("001", 9, 0),
        ("000000", 10, 0),
    ]),
    build(&[
        ("000001", 0, 0),
        ("00001", 1, 0),
        ("101", 2, 0),
        ("100", 3, 0),
        ("011", 4, 0),
        ("11", 5, 0),
        ("010", 6, 0),
        ("0001", 7, 0),
        ("001", 8, 0),
        ("000000", 9, 0),
    ]),
    build(&[
        ("000001", 0, 0),
        ("0001", 1, 0),
        ("00001", 2, 0),
        ("011", 3, 0),
        ("11", 4, 0),
        ("10", 5, 0),
        ("010", 6, 0),
        ("001", 7, 0),
        ("000000", 8, 0),
    ]),
    build(&[
        ("000001", 0, 0),
        ("000000", 1, 0),
        ("0001", 2, 0),
        ("11", 3, 0),
        ("10", 4, 0),
        ("001", 5, 0),
        ("01", 6, 0),
        ("00001", 7, 0),
    ]),
    build(&[
        ("00001", 0, 0),
        ("00000", 1, 0),
        ("001", 2, 0),
        ("11", 3, 0),
        ("10", 4, 0),
        ("01", 5, 0),
        ("0001", 6, 0),
    ]),
    build(&[
        ("0000", 0, 0),
        ("0001", 1, 0),
        ("001", 2, 0),
        ("010", 3, 0),
        ("1", 4, 0),
        ("011", 5, 0),
    ]),
    build(&[
        ("0000", 0, 0),
        ("0001", 1, 0),
        ("01", 2, 0),
        ("1", 3, 0),
        ("001", 4, 0),
    ]),
    build(&[("000", 0, 0), ("001", 1, 0), ("1", 2, 0), ("01", 3, 0)]),
    build(&[("00", 0, 0), ("01", 1, 0), ("1", 2, 0)]),
    build(&[("0", 0, 0), ("1", 1, 0)]),
];

/// `total_zeros` of 4:2:0 chroma DC blocks, by `TotalCoeff` from 1 to 3.
pub(crate) static TOTAL_ZEROS_CHROMA_DC: [Lut; 3] = [
    build(&[("1", 0, 0), ("01", 1, 0), ("001", 2, 0), ("000", 3, 0)]),
    build(&[("1", 0, 0), ("01", 1, 0), ("00", 2, 0)]),
    build(&[("1", 0, 0), ("0", 1, 0)]),
];

/// `run_before`, by `zerosLeft` from 1 to 6, then for more than 6.
pub(crate) static RUN_BEFORE: [Lut; 7] = [
    build(&[("1", 0, 0), ("0", 1, 0)]),
    build(&[("1", 0, 0), ("01", 1, 0), ("00", 2, 0)]),
    build(&[("11", 0, 0), ("10", 1, 0), ("01", 2, 0), ("00", 3, 0)]),
    build(&[
        ("11", 0, 0),
        ("10", 1, 0),
        ("01", 2, 0),
        ("001", 3, 0),
        ("000", 4, 0),
    ]),
    build(&[
        ("11", 0, 0),
        ("10", 1, 0),
        ("011", 2, 0),
        ("010", 3, 0),
        ("001", 4, 0),
        ("000", 5, 0),
    ]),
    build(&[
        ("11", 0, 0),
        ("000", 1, 0),
        ("001", 2, 0),
        ("011", 3, 0),
        ("010", 4, 0),
        ("101", 5, 0),
        ("100", 6, 0),
    ]),
    build(&[
        ("111", 0, 0),
        ("110", 1, 0),
        ("101", 2, 0),
        ("100", 3, 0),
        ("011", 4, 0),
        ("010", 5, 0),
        ("001", 6, 0),
        ("0001", 7, 0),
        ("00001", 8, 0),
        ("000001", 9, 0),
        ("0000001", 10, 0),
        ("00000001", 11, 0),
        ("000000001", 12, 0),
        ("0000000001", 13, 0),
        ("00000000001", 14, 0),
    ]),
];

/// `run_before` for `zerosLeft` from 1 to 6, whose codes are three bits at most: each code's
/// entry at every three bits that start with it, so the next three bits of the data find it
/// with no count of their leading zeros. Made from [`RUN_BEFORE`] when compiling, where a
/// table with a longer code or a gap would stop the build.
#[allow(
    clippy::indexing_slicing,
    reason = "worked out at compile time, where an index past a table stops the build"
)]
pub(crate) static SHORT_RUN_BEFORE: [[Vlc; 8]; 6] = {
    let none = Vlc { len: 0, a: 0, b: 0 };
    let mut all = [[none; 8]; 6];
    let mut t = 0;
    while t < 6 {
        all[t] = by_three_bits(&RUN_BEFORE[t]);
        t += 1;
    }
    all
};

/// The entries of `lut`, whose codes are three bits at most and leave no three bits without
/// one, by the next three bits.
#[allow(
    clippy::indexing_slicing,
    reason = "a const fn can't use get; the indices run over the patterns and the table"
)]
const fn by_three_bits(lut: &Lut) -> [Vlc; 8] {
    let mut out = [Vlc { len: 0, a: 0, b: 0 }; 8];
    let mut p = 0usize;
    while p < 8 {
        // The zeros before the first one of the three bits, and the bits after it as the
        // first of the four a `Lut` takes.
        let zeros = if p >= 4 {
            0
        } else if p >= 2 {
            1
        } else if p == 1 {
            2
        } else {
            3
        };
        let after = (p << (zeros + 2)) & 0xF;
        let e = lut[zeros][after];
        assert!(e.len >= 1 && e.len <= 3, "a code of one to three bits");
        out[p] = e;
        p += 1;
    }
    out
}
