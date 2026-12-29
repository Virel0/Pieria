//! MPEG-4 Part 2's tables. The codes and weights are what `docs/observations/mpeg4-part2.md` says
//! was measured from crafted pictures; those for the coefficients of inter blocks, the block
//! patterns, the macroblock types and the vectors are also H.263's (Tables 7, 8, 12, 14 and 16).

use std::sync::LazyLock;

use pieria_mpeg2::parts::Vlc;

pub(crate) mod coefs;

/// The scans: zigzag, alternate horizontal and alternate vertical, each place's coefficient as
/// `8 * v + u`.
#[rustfmt::skip]
pub(crate) const SCAN: [[u8; 64]; 3] = [
    [
        0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5,
        12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21, 28,
        35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51,
        58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
    ],
    [
        0, 1, 2, 3, 8, 9, 16, 17, 10, 11, 4, 5, 6, 7, 15, 14,
        13, 12, 19, 18, 24, 25, 32, 33, 26, 27, 20, 21, 22, 23, 28, 29,
        30, 31, 34, 35, 40, 41, 48, 49, 42, 43, 36, 37, 38, 39, 44, 45,
        46, 47, 50, 51, 56, 57, 58, 59, 52, 53, 54, 55, 60, 61, 62, 63,
    ],
    [
        0, 8, 16, 24, 1, 9, 2, 10, 17, 25, 32, 40, 48, 56, 57, 49,
        41, 33, 26, 18, 3, 11, 4, 12, 19, 27, 34, 42, 50, 58, 35, 43,
        51, 59, 20, 28, 5, 13, 6, 14, 21, 29, 36, 44, 52, 60, 37, 45,
        53, 61, 22, 30, 7, 15, 23, 31, 38, 46, 54, 62, 39, 47, 55, 63,
    ],
];

/// The weights of intra blocks where the stream sends none, row by row.
#[rustfmt::skip]
pub(crate) const INTRA_MATRIX: [u8; 64] = [
    8, 17, 18, 19, 21, 23, 25, 27,
    17, 18, 19, 21, 23, 25, 27, 28,
    20, 21, 22, 23, 24, 26, 28, 30,
    21, 22, 23, 24, 26, 28, 30, 32,
    22, 23, 24, 26, 28, 30, 32, 35,
    23, 24, 26, 28, 30, 32, 35, 38,
    25, 26, 28, 30, 32, 35, 38, 41,
    27, 28, 30, 32, 35, 38, 41, 45,
];

/// The weights of inter blocks where the stream sends none, row by row.
#[rustfmt::skip]
pub(crate) const INTER_MATRIX: [u8; 64] = [
    16, 17, 18, 19, 20, 21, 22, 23,
    17, 18, 19, 20, 21, 22, 23, 24,
    18, 19, 20, 21, 22, 23, 24, 25,
    19, 20, 21, 22, 23, 24, 26, 27,
    20, 21, 22, 23, 25, 26, 27, 28,
    21, 22, 23, 24, 26, 27, 28, 30,
    22, 23, 24, 26, 27, 28, 30, 31,
    23, 24, 25, 27, 28, 30, 31, 33,
];

/// A macroblock's type and which of its chroma blocks have coefficients, from its first code.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum MbType {
    /// One vector; whether a change of quantiser follows.
    Inter(bool),
    /// A vector for each luma block.
    Inter4,
    /// Intra; whether a change of quantiser follows.
    Intra(bool),
    #[default]
    Stuffing,
}

/// The codes read one at a time.
#[derive(Debug)]
pub(crate) struct Tables {
    /// The macroblock type and chroma pattern of I-pictures.
    pub(crate) intra_type: Vlc<(MbType, u8)>,
    /// The same of P-pictures.
    pub(crate) inter_type: Vlc<(MbType, u8)>,
    /// The luma blocks with coefficients, first block highest, of an intra macroblock; an inter
    /// one has the others.
    pub(crate) pattern: Vlc<u8>,
    /// A vector's difference in half samples, before scaling by its range.
    pub(crate) vector: Vlc<i8>,
    /// How many bits an intra block's DC difference has: luma, then chroma.
    pub(crate) dc_size: [Vlc<u8>; 2],
    /// Coefficients of intra blocks, then of inter ones.
    pub(crate) coefs: [Coefs; 2],
}

/// The tables, built once.
pub(crate) static TABLES: LazyLock<Tables> = LazyLock::new(|| Tables {
    intra_type: Vlc::new(&INTRA_TYPE),
    inter_type: Vlc::new(&INTER_TYPE),
    pattern: Vlc::new(&PATTERN),
    vector: Vlc::new(&VECTOR),
    dc_size: [Vlc::new(&LUMA_SIZE), Vlc::new(&CHROMA_SIZE)],
    coefs: [Coefs::new(&coefs::INTRA), Coefs::new(&coefs::INTER)],
});

pub(crate) const INTRA_TYPE: [(&str, (MbType, u8)); 9] = [
    ("1", (MbType::Intra(false), 0)),
    ("001", (MbType::Intra(false), 1)),
    ("010", (MbType::Intra(false), 2)),
    ("011", (MbType::Intra(false), 3)),
    ("0001", (MbType::Intra(true), 0)),
    ("0000 01", (MbType::Intra(true), 1)),
    ("0000 10", (MbType::Intra(true), 2)),
    ("0000 11", (MbType::Intra(true), 3)),
    ("0000 0000 1", (MbType::Stuffing, 0)),
];

pub(crate) const INTER_TYPE: [(&str, (MbType, u8)); 21] = [
    ("1", (MbType::Inter(false), 0)),
    ("0011", (MbType::Inter(false), 1)),
    ("0010", (MbType::Inter(false), 2)),
    ("0001 01", (MbType::Inter(false), 3)),
    ("011", (MbType::Inter(true), 0)),
    ("0000 111", (MbType::Inter(true), 1)),
    ("0000 110", (MbType::Inter(true), 2)),
    ("0000 0010 1", (MbType::Inter(true), 3)),
    ("010", (MbType::Inter4, 0)),
    ("0000 101", (MbType::Inter4, 1)),
    ("0000 100", (MbType::Inter4, 2)),
    ("0000 0101", (MbType::Inter4, 3)),
    ("0001 1", (MbType::Intra(false), 0)),
    ("0000 0100", (MbType::Intra(false), 1)),
    ("0000 0011", (MbType::Intra(false), 2)),
    ("0000 011", (MbType::Intra(false), 3)),
    ("0001 00", (MbType::Intra(true), 0)),
    ("0000 0010 0", (MbType::Intra(true), 1)),
    ("0000 0001 1", (MbType::Intra(true), 2)),
    ("0000 0001 0", (MbType::Intra(true), 3)),
    ("0000 0000 1", (MbType::Stuffing, 0)),
];

pub(crate) const PATTERN: [(&str, u8); 16] = [
    ("0011", 0),
    ("0010 1", 1),
    ("0010 0", 2),
    ("1001", 3),
    ("0001 1", 4),
    ("0111", 5),
    ("0000 10", 6),
    ("1011", 7),
    ("0001 0", 8),
    ("0000 11", 9),
    ("0101", 10),
    ("1010", 11),
    ("0100", 12),
    ("1000", 13),
    ("0110", 14),
    ("11", 15),
];

#[rustfmt::skip]
pub(crate) const VECTOR: [(&str, i8); 65] = [
    ("0000 0000 0010 1", -32),
    ("0000 0000 0011 1", -31),
    ("0000 0000 0101", -30),
    ("0000 0000 0111", -29),
    ("0000 0000 1001", -28),
    ("0000 0000 1011", -27),
    ("0000 0000 1101", -26),
    ("0000 0000 1111", -25),
    ("0000 0001 001", -24),
    ("0000 0001 011", -23),
    ("0000 0001 101", -22),
    ("0000 0001 111", -21),
    ("0000 0010 001", -20),
    ("0000 0010 011", -19),
    ("0000 0010 101", -18),
    ("0000 0010 111", -17),
    ("0000 0011 001", -16),
    ("0000 0011 011", -15),
    ("0000 0011 101", -14),
    ("0000 0011 111", -13),
    ("0000 0100 001", -12),
    ("0000 0100 011", -11),
    ("0000 0100 11", -10),
    ("0000 0101 01", -9),
    ("0000 0101 11", -8),
    ("0000 0111", -7),
    ("0000 1001", -6),
    ("0000 1011", -5),
    ("0000 111", -4),
    ("0001 1", -3),
    ("0011", -2),
    ("011", -1),
    ("1", 0),
    ("010", 1),
    ("0010", 2),
    ("0001 0", 3),
    ("0000 110", 4),
    ("0000 1010", 5),
    ("0000 1000", 6),
    ("0000 0110", 7),
    ("0000 0101 10", 8),
    ("0000 0101 00", 9),
    ("0000 0100 10", 10),
    ("0000 0100 010", 11),
    ("0000 0100 000", 12),
    ("0000 0011 110", 13),
    ("0000 0011 100", 14),
    ("0000 0011 010", 15),
    ("0000 0011 000", 16),
    ("0000 0010 110", 17),
    ("0000 0010 100", 18),
    ("0000 0010 010", 19),
    ("0000 0010 000", 20),
    ("0000 0001 110", 21),
    ("0000 0001 100", 22),
    ("0000 0001 010", 23),
    ("0000 0001 000", 24),
    ("0000 0000 1110", 25),
    ("0000 0000 1100", 26),
    ("0000 0000 1010", 27),
    ("0000 0000 1000", 28),
    ("0000 0000 0110", 29),
    ("0000 0000 0100", 30),
    ("0000 0000 0011 0", 31),
    ("0000 0000 0010 0", 32),
];

pub(crate) const LUMA_SIZE: [(&str, u8); 9] = [
    ("011", 0),
    ("11", 1),
    ("10", 2),
    ("010", 3),
    ("001", 4),
    ("0001", 5),
    ("0000 1", 6),
    ("0000 01", 7),
    ("0000 001", 8),
];

pub(crate) const CHROMA_SIZE: [(&str, u8); 9] = [
    ("11", 0),
    ("10", 1),
    ("01", 2),
    ("001", 3),
    ("0001", 4),
    ("0000 1", 5),
    ("0000 01", 6),
    ("0000 001", 7),
    ("0000 0001", 8),
];

/// How many bits the coefficients' codes have at most, without their sign.
const CODE_BITS: u32 = 12;

/// A coefficient's code: whether it is the block's last, the zeros before it, its magnitude, and
/// the code's length without the sign; a length of 0 where no code matches.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Coef {
    pub(crate) last: bool,
    pub(crate) run: u8,
    pub(crate) level: u8,
    pub(crate) len: u8,
}

/// A table of coefficient codes, looked up by their next [`CODE_BITS`] bits, and what its first two
/// escapes add.
#[derive(Debug)]
pub(crate) struct Coefs {
    codes: Vec<Coef>,
    /// For the last coefficient and any other, the highest level a run has a code for.
    levels: [[u8; 64]; 2],
    /// The longest run a level has a code for.
    runs: [[u8; 64]; 2],
}

impl Coefs {
    fn new(codes: &[(&str, (u8, u8, u8))]) -> Self {
        let mut c = Self {
            codes: vec![Coef::default(); 1 << CODE_BITS],
            levels: [[0; 64]; 2],
            runs: [[0; 64]; 2],
        };
        for &(code, (last, run, level)) in codes {
            let (bits, len) = code
                .bytes()
                .filter(|b| *b != b' ')
                .fold((0usize, 0u32), |(v, n), b| {
                    ((v << 1) | usize::from(b == b'1'), n + 1)
                });
            let spare = CODE_BITS.saturating_sub(len);
            let coef = Coef {
                last: last == 1,
                run,
                level,
                len: len as u8,
            };
            for e in c.codes.iter_mut().skip(bits << spare).take(1 << spare) {
                *e = coef;
            }
            let most = |t: &mut [[u8; 64]; 2], at: u8, v: u8| {
                if let Some(m) = t
                    .get_mut(usize::from(last))
                    .and_then(|t| t.get_mut(usize::from(at)))
                {
                    *m = (*m).max(v);
                }
            };
            most(&mut c.levels, run, level);
            most(&mut c.runs, level, run);
        }
        c
    }

    /// The code at the top of `window`.
    #[inline(always)]
    pub(crate) fn lookup(&self, window: u32) -> Coef {
        self.codes
            .get((window >> (32 - CODE_BITS)) as usize)
            .copied()
            .unwrap_or_default()
    }

    /// The highest level a coefficient with `c`'s run has a code for.
    pub(crate) fn most_level(&self, c: Coef) -> i32 {
        let t = self.levels.get(usize::from(c.last));
        i32::from(
            t.and_then(|t| t.get(usize::from(c.run)))
                .copied()
                .unwrap_or(0),
        )
    }

    /// The longest run a coefficient with `c`'s level has a code for.
    pub(crate) fn most_run(&self, c: Coef) -> usize {
        let t = self.runs.get(usize::from(c.last));
        usize::from(
            t.and_then(|t| t.get(usize::from(c.level)))
                .copied()
                .unwrap_or(0),
        )
    }
}
