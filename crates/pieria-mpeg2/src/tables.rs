//! H.262's code tables (Annex B), scan orders (7.3), default weighting matrices (6.3.11) and
//! quantiser scales (Table 7-6), each copied from the 02/2000 edition of the specification.
//! The code tables are built once, the first time a decoder needs them.

use std::sync::LazyLock;

use crate::vlc::Vlc;

pub(crate) mod dct;

/// What a DCT coefficient code means: a run of zero coefficients and the level of the one
/// after, or End of block or Escape.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Coef {
    /// How many coefficients are zero before this one; [`Coef::END`] and [`Coef::ESCAPE`] use
    /// values a run can't take.
    pub(crate) run: u8,
    /// The coefficient's magnitude.
    pub(crate) level: u8,
}

impl Coef {
    /// End of block.
    pub(crate) const END: Self = Self { run: 64, level: 0 };
    /// Escape: the run and the signed level follow as fixed-length codes (Table B.16).
    pub(crate) const ESCAPE: Self = Self { run: 65, level: 0 };
}

/// What `macroblock_type` says, as bits: [`QUANT`], [`FORWARD`], [`BACKWARD`], [`PATTERN`] and
/// [`INTRA`].
pub(crate) type MbType = u8;
/// `macroblock_quant`: a new `quantiser_scale_code` follows.
pub(crate) const QUANT: MbType = 1;
/// `macroblock_motion_forward`.
pub(crate) const FORWARD: MbType = 2;
/// `macroblock_motion_backward`.
pub(crate) const BACKWARD: MbType = 4;
/// `macroblock_pattern`: a coded block pattern follows.
pub(crate) const PATTERN: MbType = 8;
/// `macroblock_intra`.
pub(crate) const INTRA: MbType = 16;

/// The value Table B.1 gives `macroblock_escape`, which no increment takes.
pub(crate) const MB_ESCAPE: u8 = 0;

/// Every table, built.
#[derive(Debug)]
pub(crate) struct Tables {
    /// Table B.1, `macroblock_address_increment`.
    pub(crate) address: Vlc<u8>,
    /// Tables B.2, B.3 and B.4, `macroblock_type` in I-, P- and B-pictures.
    pub(crate) mb_type: [Vlc<MbType>; 3],
    /// Table B.9, `coded_block_pattern_420`.
    pub(crate) pattern: Vlc<u8>,
    /// Table B.10, `motion_code`.
    pub(crate) motion: Vlc<i8>,
    /// Table B.11, `dmvector`.
    pub(crate) dmvector: Vlc<i8>,
    /// Tables B.12 and B.13, `dct_dc_size` for luminance and chrominance.
    pub(crate) dc_size: [Vlc<u8>; 2],
    /// Tables B.14 and B.15, DCT coefficients.
    pub(crate) dct: [Coefs; 2],
}

/// How many leading bits [`Coefs`]' short table is indexed by.
const SHORT: u32 = 10;

/// A table of DCT coefficient codes, and beside it, for each value of the next [`SHORT`] bits,
/// what they hold if they hold a whole code: End of block, or a run and a level with the
/// level's sign bit after it, as the number of bits taken, the run and the signed level.
#[derive(Debug)]
pub(crate) struct Coefs {
    pub(crate) vlc: Vlc<Coef>,
    short: Vec<u32>,
}

/// An entry of [`Coefs`]' short table: no bits taken where the bits hold no whole code.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Short {
    pub(crate) len: u32,
    /// The run, or [`Coef::END`]'s.
    pub(crate) run: u8,
    pub(crate) level: i32,
}

impl Coefs {
    /// The table of `codes`, as [`Vlc::new`] takes them.
    fn new(codes: &[(&str, Coef)]) -> Self {
        let vlc = Vlc::new(codes);
        let short = (0..1u32 << SHORT)
            .map(|prefix| {
                let window = prefix << (32 - SHORT);
                let Some((code, len)) = vlc.lookup(window) else {
                    return 0;
                };
                let whole = vlc.lookup(window | (u32::MAX >> SHORT)) == Some((code, len));
                if !whole || code == Coef::ESCAPE {
                    return 0;
                }
                if code == Coef::END {
                    return len | u32::from(code.run) << 5;
                }
                if len >= SHORT {
                    return 0;
                }
                let negative = (window << len) >> 31 == 1;
                let level = i32::from(code.level);
                let level = if negative { -level } else { level };
                (len + 1) | u32::from(code.run) << 5 | (level as u32) << 16
            })
            .collect();
        Self { vlc, short }
    }

    /// The short table's entry for `window`, the next 32 bits.
    #[inline(always)]
    pub(crate) fn short(&self, window: u32) -> Short {
        let e = self
            .short
            .get((window >> (32 - SHORT)) as usize)
            .copied()
            .unwrap_or(0);
        Short {
            len: e & 31,
            run: ((e >> 5) & 127) as u8,
            level: (e as i32) >> 16,
        }
    }
}

/// The tables, built on first use.
pub(crate) static TABLES: LazyLock<Tables> = LazyLock::new(|| Tables {
    address: Vlc::new(&ADDRESS),
    mb_type: [
        Vlc::new(&MB_TYPE_I),
        Vlc::new(&MB_TYPE_P),
        Vlc::new(&MB_TYPE_B),
    ],
    pattern: Vlc::new(&PATTERN_420),
    motion: Vlc::new(&MOTION_CODE),
    dmvector: Vlc::new(&[("11", -1), ("0", 0), ("10", 1)]),
    dc_size: [Vlc::new(&DC_SIZE_LUMA), Vlc::new(&DC_SIZE_CHROMA)],
    dct: [Coefs::new(&dct::DCT_ZERO), Coefs::new(&dct::DCT_ONE)],
});

/// Table B.1.
pub(crate) const ADDRESS: [(&str, u8); 34] = [
    ("1", 1),
    ("011", 2),
    ("010", 3),
    ("0011", 4),
    ("0010", 5),
    ("0001 1", 6),
    ("0001 0", 7),
    ("0000 111", 8),
    ("0000 110", 9),
    ("0000 1011", 10),
    ("0000 1010", 11),
    ("0000 1001", 12),
    ("0000 1000", 13),
    ("0000 0111", 14),
    ("0000 0110", 15),
    ("0000 0101 11", 16),
    ("0000 0101 10", 17),
    ("0000 0101 01", 18),
    ("0000 0101 00", 19),
    ("0000 0100 11", 20),
    ("0000 0100 10", 21),
    ("0000 0100 011", 22),
    ("0000 0100 010", 23),
    ("0000 0100 001", 24),
    ("0000 0100 000", 25),
    ("0000 0011 111", 26),
    ("0000 0011 110", 27),
    ("0000 0011 101", 28),
    ("0000 0011 100", 29),
    ("0000 0011 011", 30),
    ("0000 0011 010", 31),
    ("0000 0011 001", 32),
    ("0000 0011 000", 33),
    ("0000 0001 000", MB_ESCAPE),
];

/// Table B.2.
pub(crate) const MB_TYPE_I: [(&str, MbType); 2] = [("1", INTRA), ("01", QUANT | INTRA)];

/// Table B.3.
pub(crate) const MB_TYPE_P: [(&str, MbType); 7] = [
    ("1", FORWARD | PATTERN),
    ("01", PATTERN),
    ("001", FORWARD),
    ("0001 1", INTRA),
    ("0001 0", QUANT | FORWARD | PATTERN),
    ("0000 1", QUANT | PATTERN),
    ("0000 01", QUANT | INTRA),
];

/// Table B.4.
pub(crate) const MB_TYPE_B: [(&str, MbType); 11] = [
    ("10", FORWARD | BACKWARD),
    ("11", FORWARD | BACKWARD | PATTERN),
    ("010", BACKWARD),
    ("011", BACKWARD | PATTERN),
    ("0010", FORWARD),
    ("0011", FORWARD | PATTERN),
    ("0001 1", INTRA),
    ("0001 0", QUANT | FORWARD | BACKWARD | PATTERN),
    ("0000 11", QUANT | FORWARD | PATTERN),
    ("0000 10", QUANT | BACKWARD | PATTERN),
    ("0000 01", QUANT | INTRA),
];

/// Table B.9. The last code, a pattern of 0, isn't used with 4:2:0.
pub(crate) const PATTERN_420: [(&str, u8); 64] = [
    ("111", 60),
    ("1101", 4),
    ("1100", 8),
    ("1011", 16),
    ("1010", 32),
    ("1001 1", 12),
    ("1001 0", 48),
    ("1000 1", 20),
    ("1000 0", 40),
    ("0111 1", 28),
    ("0111 0", 44),
    ("0110 1", 52),
    ("0110 0", 56),
    ("0101 1", 1),
    ("0101 0", 61),
    ("0100 1", 2),
    ("0100 0", 62),
    ("0011 11", 24),
    ("0011 10", 36),
    ("0011 01", 3),
    ("0011 00", 63),
    ("0010 111", 5),
    ("0010 110", 9),
    ("0010 101", 17),
    ("0010 100", 33),
    ("0010 011", 6),
    ("0010 010", 10),
    ("0010 001", 18),
    ("0010 000", 34),
    ("0001 1111", 7),
    ("0001 1110", 11),
    ("0001 1101", 19),
    ("0001 1100", 35),
    ("0001 1011", 13),
    ("0001 1010", 49),
    ("0001 1001", 21),
    ("0001 1000", 41),
    ("0001 0111", 14),
    ("0001 0110", 50),
    ("0001 0101", 22),
    ("0001 0100", 42),
    ("0001 0011", 15),
    ("0001 0010", 51),
    ("0001 0001", 23),
    ("0001 0000", 43),
    ("0000 1111", 25),
    ("0000 1110", 37),
    ("0000 1101", 26),
    ("0000 1100", 38),
    ("0000 1011", 29),
    ("0000 1010", 45),
    ("0000 1001", 53),
    ("0000 1000", 57),
    ("0000 0111", 30),
    ("0000 0110", 46),
    ("0000 0101", 54),
    ("0000 0100", 58),
    ("0000 0011 1", 31),
    ("0000 0011 0", 47),
    ("0000 0010 1", 55),
    ("0000 0010 0", 59),
    ("0000 0001 1", 27),
    ("0000 0001 0", 39),
    ("0000 0000 1", 0),
];

/// Table B.10.
pub(crate) const MOTION_CODE: [(&str, i8); 33] = [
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
];

/// Table B.12.
pub(crate) const DC_SIZE_LUMA: [(&str, u8); 12] = [
    ("100", 0),
    ("00", 1),
    ("01", 2),
    ("101", 3),
    ("110", 4),
    ("1110", 5),
    ("1111 0", 6),
    ("1111 10", 7),
    ("1111 110", 8),
    ("1111 1110", 9),
    ("1111 1111 0", 10),
    ("1111 1111 1", 11),
];

/// Table B.13.
pub(crate) const DC_SIZE_CHROMA: [(&str, u8); 12] = [
    ("00", 0),
    ("01", 1),
    ("10", 2),
    ("110", 3),
    ("1110", 4),
    ("1111 0", 5),
    ("1111 10", 6),
    ("1111 110", 7),
    ("1111 1110", 8),
    ("1111 1111 0", 9),
    ("1111 1111 10", 10),
    ("1111 1111 11", 11),
];

/// The scans of Figures 7-2 (`scan[0]`) and 7-3 (`scan[1]`), inverted: for each place in the
/// scan, the coefficient's place in the block, row by row (`8 * v + u`). The tests check they
/// invert the figures, which [`ZIGZAG`] and [`ALTERNATE`] copy.
pub(crate) const SCAN: [[u8; 64]; 2] = [
    [
        0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27,
        20, 13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51,
        58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
    ],
    [
        0, 8, 16, 24, 1, 9, 2, 10, 17, 25, 32, 40, 48, 56, 57, 49, 41, 33, 26, 18, 3, 11, 4, 12,
        19, 27, 34, 42, 50, 58, 35, 43, 51, 59, 20, 28, 5, 13, 6, 14, 21, 29, 36, 44, 52, 60, 37,
        45, 53, 61, 22, 30, 7, 15, 23, 31, 38, 46, 54, 62, 39, 47, 55, 63,
    ],
];

/// Figure 7-2: `scan[0][v][u]`, row by row.
#[cfg(test)]
#[rustfmt::skip]
pub(crate) const ZIGZAG: [u8; 64] = [
    0, 1, 5, 6, 14, 15, 27, 28,
    2, 4, 7, 13, 16, 26, 29, 42,
    3, 8, 12, 17, 25, 30, 41, 43,
    9, 11, 18, 24, 31, 40, 44, 53,
    10, 19, 23, 32, 39, 45, 52, 54,
    20, 22, 33, 38, 46, 51, 55, 60,
    21, 34, 37, 47, 50, 56, 59, 61,
    35, 36, 48, 49, 57, 58, 62, 63,
];

/// Figure 7-3: `scan[1][v][u]`, row by row.
#[cfg(test)]
#[rustfmt::skip]
pub(crate) const ALTERNATE: [u8; 64] = [
    0, 4, 6, 20, 22, 36, 38, 52,
    1, 5, 7, 21, 23, 37, 39, 53,
    2, 8, 19, 24, 34, 40, 50, 54,
    3, 9, 18, 25, 35, 41, 51, 55,
    10, 17, 26, 30, 42, 46, 56, 60,
    11, 16, 27, 31, 43, 47, 57, 61,
    12, 15, 28, 32, 44, 48, 58, 62,
    13, 14, 29, 33, 45, 49, 59, 63,
];

/// The default intra weighting matrix (6.3.11), row by row; the non-intra default is 16 at
/// every place.
#[rustfmt::skip]
pub(crate) const DEFAULT_INTRA: [u8; 64] = [
    8, 16, 19, 22, 26, 27, 29, 34,
    16, 16, 22, 24, 27, 29, 34, 37,
    19, 22, 26, 27, 29, 34, 34, 38,
    22, 22, 26, 27, 29, 34, 37, 40,
    22, 26, 27, 29, 32, 35, 40, 48,
    26, 27, 29, 32, 35, 40, 48, 58,
    26, 27, 29, 34, 38, 46, 56, 69,
    27, 29, 35, 38, 46, 56, 69, 83,
];

/// Table 7-6: `quantiser_scale` for each `quantiser_scale_code`, with `q_scale_type` 0 and 1.
/// Code 0 is forbidden; it reads as 0 here, which a slice's reader refuses.
pub(crate) const QUANTISER_SCALE: [[u8; 32]; 2] = [
    [
        0, 2, 4, 6, 8, 10, 12, 14, 16, 18, 20, 22, 24, 26, 28, 30, 32, 34, 36, 38, 40, 42, 44, 46,
        48, 50, 52, 54, 56, 58, 60, 62,
    ],
    [
        0, 1, 2, 3, 4, 5, 6, 7, 8, 10, 12, 14, 16, 18, 20, 22, 24, 28, 32, 36, 40, 44, 48, 52, 56,
        64, 72, 80, 88, 96, 104, 112,
    ],
];

#[cfg(test)]
mod tests;
