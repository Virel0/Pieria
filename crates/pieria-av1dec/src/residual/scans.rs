//! The coefficients of a transform block in scan order (5.11.41), each with all that reading
//! it takes from its place in the block (8.3.2), worked out when the crate is built.

use pieria_av1_tables as tables;

use super::tx_type::tx_class;
use crate::consts::tx;
use crate::transform::COEF_SIDE;

/// How far apart rows lie among the levels being read: the longest one, 32 entries, and the
/// four after it that contexts reach.
pub(super) const LEVELS_STRIDE: usize = 36;

/// A coefficient's place, from the lowest bit on: 10 bits of its place among a block's
/// dequantized coefficients (`transform::Coefs`), 11 of its place among the levels, 6 of what
/// its place adds to the context of `coeff_base`, and 4 to that of `coeff_br`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Place(u32);

impl Place {
    /// The coefficient at (`row`, `col`) of a block of size `tx`, read as one of `class`.
    #[allow(
        clippy::indexing_slicing,
        reason = "a const fn can't use get; the indices are held to the tables' sizes, and one \
                  outside stops the build"
    )]
    const fn new(row: usize, col: usize, tx: usize, class: usize) -> Self {
        const fn at_most(v: usize, most: usize) -> usize {
            if v < most { v } else { most }
        }
        let first = row == 0 && col == 0;
        let along = if class == 2 { row } else { col };
        let base = if class != 0 {
            tables::COEFF_BASE_POS_CTX_OFFSET[at_most(along, 2)]
        } else {
            tables::COEFF_BASE_CTX_OFFSET[tx * 25 + at_most(row, 4) * 5 + at_most(col, 4)]
        };
        let near = if class == 0 {
            row < 2 && col < 2
        } else {
            along == 0
        };
        let br = if first {
            0
        } else if near {
            7
        } else {
            14
        };
        let level = row * LEVELS_STRIDE + col;
        Self((col * COEF_SIDE + row) as u32 | (level as u32) << 10 | (base as u32) << 21 | br << 27)
    }

    /// Its place in `transform::Coefs`.
    #[inline(always)]
    pub(super) fn coef(self) -> usize {
        self.0 as usize & 0x3FF
    }

    /// Its place among the levels.
    #[inline(always)]
    pub(super) fn level(self) -> usize {
        (self.0 >> 10) as usize & 0x7FF
    }

    /// What it adds to the context of `coeff_base`.
    #[inline(always)]
    pub(super) fn base(self) -> usize {
        (self.0 >> 21) as usize & 0x3F
    }

    /// What it adds to the context of `coeff_br`.
    #[inline(always)]
    pub(super) fn br(self) -> usize {
        (self.0 >> 27) as usize
    }

    /// The place and, above it, a level of 4 bits at most.
    #[inline(always)]
    pub(super) fn with(self, level: u32) -> Self {
        Self(self.0 & 0x1F_FFFF | level << 21)
    }

    /// The level [`Place::with`] was given.
    #[inline(always)]
    pub(super) fn held(self) -> u32 {
        self.0 >> 21
    }
}

/// The places of `scan` in a block `1 << bwl` coefficients wide of size `tx`.
#[allow(
    clippy::indexing_slicing,
    reason = "a const fn can't use get; i stays below the length both arrays have"
)]
const fn places<const N: usize>(
    scan: &[u16; N],
    bwl: usize,
    tx: usize,
    class: usize,
) -> [Place; N] {
    let mut places = [Place(0); N];
    let mut i = 0;
    while i < N {
        let pos = scan[i] as usize;
        places[i] = Place::new(pos >> bwl, pos & ((1 << bwl) - 1), tx, class);
        i += 1;
    }
    places
}

/// The places of a scan of `tables`, as a static.
macro_rules! of {
    ($scan:ident, $bwl:literal, $tx:expr, $class:literal) => {
        const { &places(&tables::$scan, $bwl, $tx, $class) }
    };
}

/// The default scans, which the two-dimensional classes use, by the transform size. A size
/// with a side of 64 is read as the one its coded part has, and its contexts are the same but
/// for two of them.
static DEFAULT: [&[Place]; tx::SIZES_ALL] = [
    of!(DEFAULT_SCAN_4X4, 2, 0, 0),
    of!(DEFAULT_SCAN_8X8, 3, 1, 0),
    of!(DEFAULT_SCAN_16X16, 4, 2, 0),
    of!(DEFAULT_SCAN_32X32, 5, tx::T32X32, 0),
    of!(DEFAULT_SCAN_32X32, 5, tx::T32X32, 0),
    of!(DEFAULT_SCAN_4X8, 2, 5, 0),
    of!(DEFAULT_SCAN_8X4, 3, 6, 0),
    of!(DEFAULT_SCAN_8X16, 3, 7, 0),
    of!(DEFAULT_SCAN_16X8, 4, 8, 0),
    of!(DEFAULT_SCAN_16X32, 4, tx::T16X32, 0),
    of!(DEFAULT_SCAN_32X16, 5, tx::T32X16, 0),
    of!(DEFAULT_SCAN_32X32, 5, tx::T32X64, 0),
    of!(DEFAULT_SCAN_32X32, 5, tx::T64X32, 0),
    of!(DEFAULT_SCAN_4X16, 2, 13, 0),
    of!(DEFAULT_SCAN_16X4, 4, 14, 0),
    of!(DEFAULT_SCAN_8X32, 3, 15, 0),
    of!(DEFAULT_SCAN_32X8, 5, 16, 0),
    of!(DEFAULT_SCAN_16X32, 4, tx::T16X32, 0),
    of!(DEFAULT_SCAN_32X16, 5, tx::T32X16, 0),
];

/// The scans of the horizontal class and of the vertical one, by the transform size, of the
/// sizes that have such transforms.
static ONE_WAY: [[&[Place]; tx::SIZES_ALL]; 2] = {
    macro_rules! ways {
        ($class:literal $($tx:literal $scan:ident $bwl:literal)*) => {{
            let mut all: [&[Place]; tx::SIZES_ALL] = [&[]; tx::SIZES_ALL];
            $(all[$tx] = of!($scan, $bwl, $tx, $class);)*
            all
        }};
    }
    [
        ways!(1
            0 MCOL_SCAN_4X4 2  1 MCOL_SCAN_8X8 3  2 MCOL_SCAN_16X16 4
            5 MCOL_SCAN_4X8 2  6 MCOL_SCAN_8X4 3  7 MCOL_SCAN_8X16 3  8 MCOL_SCAN_16X8 4
            13 MCOL_SCAN_4X16 2  14 MCOL_SCAN_16X4 4),
        ways!(2
            0 MROW_SCAN_4X4 2  1 MROW_SCAN_8X8 3  2 MROW_SCAN_16X16 4
            5 MROW_SCAN_4X8 2  6 MROW_SCAN_8X4 3  7 MROW_SCAN_8X16 3  8 MROW_SCAN_16X8 4
            13 MROW_SCAN_4X16 2  14 MROW_SCAN_16X4 4),
    ]
};

/// `get_scan( txSz )` for a block of `tx_type`, and the class its contexts go by, as
/// [`tx_class`] gives it.
pub(super) fn scan(tx_size: usize, tx_type: usize) -> (&'static [Place], usize) {
    let class = tx_class(tx_type);
    let by_size = |scans: &[&'static [Place]; tx::SIZES_ALL]| {
        let scan = scans.get(tx_size).copied();
        scan.unwrap_or_default()
    };
    let one_way = ONE_WAY.get(class.wrapping_sub(1)).map(by_size);
    match one_way {
        Some(scan) if !scan.is_empty() => (scan, class),
        _ => (by_size(&DEFAULT), 0),
    }
}

#[cfg(test)]
mod tests;
