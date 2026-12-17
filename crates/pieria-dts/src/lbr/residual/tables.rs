//! The code tables of grid 1 (tables 9-59 and 9-60, as printed), read as table 9-18 walks them.

/// `fstRsdAmp`, a band's first value: (A, B) for each row, row 0 unused.
#[rustfmt::skip]
pub(in crate::lbr) const FIRST: [(u8, u8); 48] = [
    (1, 0), (1, 38), (1, 28), (1, 4), (1, 2), (255, 12), (255, 17), (1, 6), (1, 4), (1, 2),
    (255, 1), (255, 8), (255, 9), (1, 6), (1, 4), (1, 2), (255, 20), (255, 3), (255, 5), (1, 2),
    (255, 6), (1, 2), (255, 2), (1, 6), (1, 2), (255, 22), (1, 2), (255, 23), (255, 0), (255, 21),
    (1, 8), (1, 2), (255, 11), (1, 2), (255, 19), (1, 2), (255, 7), (255, 4), (255, 16), (1, 6),
    (1, 4), (1, 2), (255, 10), (255, 18), (255, 15), (1, 2), (255, 13), (255, 14),
];

/// `rsdAppx`, the distance to a band's next value less 1: (A, B) for each row, row 0 unused.
#[rustfmt::skip]
pub(in crate::lbr) const DISTANCE: [(u8, u8); 12] = [
    (1, 0), (1, 2), (255, 1), (1, 2), (255, 2), (1, 2), (255, 3), (1, 2), (255, 4), (1, 2),
    (255, 5), (255, 0),
];

/// `rsdAmp`, the change to a band's next value: (A, B) for each row, row 0 unused.
#[rustfmt::skip]
pub(in crate::lbr) const CHANGE: [(u8, u8); 66] = [
    (1, 0), (1, 32), (1, 4), (1, 2), (255, 2), (255, 1), (1, 2), (255, 5), (1, 24), (1, 22),
    (1, 18), (1, 12), (1, 2), (255, 14), (1, 2), (255, 20), (1, 2), (255, 26), (1, 4), (1, 2),
    (255, 25), (255, 32), (255, 19), (1, 2), (255, 16), (1, 2), (255, 24), (255, 17), (1, 2),
    (255, 12), (255, 13), (255, 9), (255, 7), (1, 2), (255, 3), (1, 2), (255, 4), (1, 28), (1, 4),
    (1, 2), (255, 8), (255, 11), (1, 22), (1, 4), (1, 2), (255, 18), (255, 15), (1, 16), (1, 12),
    (1, 10), (1, 2), (255, 30), (1, 4), (1, 2), (255, 36), (255, 34), (1, 2), (255, 29), (255, 0),
    (255, 21), (1, 2), (255, 28), (255, 23), (255, 22), (255, 10), (255, 6),
];

/// `avgG3`, a grid 3 average plus 16: (A, B) for each row, row 0 unused.
#[rustfmt::skip]
pub(in crate::lbr) const AVERAGE: [(u8, u8); 36] = [
    (1, 0), (1, 32), (1, 30), (1, 10), (1, 2), (255, 14), (1, 6), (1, 2), (255, 11), (1, 2),
    (255, 19), (255, 9), (255, 13), (1, 18), (1, 16), (1, 2), (255, 10), (1, 4), (1, 2), (255, 20),
    (255, 8), (1, 8), (1, 6), (1, 2), (255, 6), (1, 2), (255, 23), (255, 0), (255, 21), (255, 7),
    (255, 12), (255, 18), (255, 16), (1, 2), (255, 15), (255, 17),
];

/// Where each subband from 2 on takes its grid 1 level (`docs/observations/dts-lbr.md`): bands a
/// and b of the chunk and b's weight w in 128ths, the level being ((128 − w) · a + w · b) >> 7.
/// Bands 0 to 3 and 4 to 8 sit at subbands 2, 3, 4 and 5, 6, 9, 13, 18, 24 and 31, and a
/// subband between two of them takes round(128 k / n) of the upper, k subbands up a gap of n.
/// Table 9-44's weights aren't what ffmpeg's decoder applies.
#[rustfmt::skip]
pub(in crate::lbr) const LEVELS: [(u8, u8, u8); 30] = [
    (0, 0, 0), (1, 1, 0), (2, 2, 0), (2, 2, 0), (3, 4, 0), (3, 4, 43), (3, 4, 85), (4, 5, 0),
    (4, 5, 32), (4, 5, 64), (4, 5, 96), (5, 6, 0), (5, 6, 26), (5, 6, 51), (5, 6, 77),
    (5, 6, 102), (6, 7, 0), (6, 7, 21), (6, 7, 43), (6, 7, 64), (6, 7, 85), (6, 7, 107),
    (7, 8, 0), (7, 8, 18), (7, 8, 37), (7, 8, 55), (7, 8, 73), (7, 8, 91), (7, 8, 110),
    (8, 8, 0),
];

/// Grid 2's band for each subband (table 9-27's `ScalefactorToGrid2`), as measured: the first
/// time samples chunk's band for subbands 4 to 9 and the second chunk's two for 10 to 17 and 18
/// to 31. Subbands 0 to 3 take no grid 2 value.
#[rustfmt::skip]
pub(in crate::lbr) const GRID_2_BAND: [usize; 32] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2,
];

/// `stGrid`, a stereo part's code (table 9-60, as printed): (A, B) for each row, row 0 unused.
#[rustfmt::skip]
pub(in crate::lbr) const ST_GRID: [(u8, u8); 44] = [
    (1, 0), (1, 42), (1, 40), (1, 4), (1, 2), (255, 4), (255, 3), (1, 2), (255, 8), (1, 32),
    (1, 10), (1, 8), (1, 2), (255, 14), (1, 2), (255, 7), (1, 2), (255, 9), (255, 22), (255, 12),
    (1, 20), (1, 14), (1, 2), (255, 16), (1, 2), (255, 11), (1, 2), (255, 13), (1, 4), (1, 2),
    (255, 17), (255, 15), (1, 2), (255, 24), (255, 0), (1, 2), (255, 18), (1, 2), (255, 20),
    (255, 2), (255, 5), (255, 10), (255, 1), (255, 6),
];
