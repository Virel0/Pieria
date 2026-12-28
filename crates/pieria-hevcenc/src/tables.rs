//! Numbers from ITU-T H.265 that more than one part of the encoder needs.

pub(crate) mod contexts;
pub(crate) mod engine;
pub(crate) mod matrix;

/// The coarsest quantiser.
pub(crate) const MAX_QP: u8 = 51;

/// `levelScale` (8.6.4.2): what a level is multiplied by to scale it, by the quantiser's
/// remainder of 6.
pub(crate) const LEVEL_SCALE: [i32; 6] = [40, 45, 51, 57, 64, 72];

/// What a coefficient is multiplied by to quantise it: `2^20 / LEVEL_SCALE`, rounded, so that
/// scaling brings it back.
pub(crate) const QUANT_SCALE: [i32; 6] = [26214, 23302, 20560, 18396, 16384, 14564];

/// Chroma's quantiser `QpC` for `qPi` (table 8-10), with 4:2:0.
pub(crate) fn chroma_qp(qpi: i32) -> i32 {
    const MIDDLE: [i32; 14] = [29, 30, 31, 32, 33, 33, 34, 34, 35, 35, 36, 36, 37, 37];
    match qpi {
        ..30 => qpi,
        30..=43 => MIDDLE.get((qpi - 30) as usize).copied().unwrap_or(37),
        _ => qpi - 6,
    }
}

/// `intraPredAngle` for modes 2 to 34 (table 8-5).
pub(crate) const ANGLES: [i8; 33] = [
    32, 26, 21, 17, 13, 9, 5, 2, 0, -2, -5, -9, -13, -17, -21, -26, -32, -26, -21, -17, -13, -9,
    -5, -2, 0, 2, 5, 9, 13, 17, 21, 26, 32,
];

/// `invAngle` for modes 11 to 25 (table 8-6).
pub(crate) const INVERSE_ANGLES: [i16; 15] = [
    -4096, -1638, -910, -630, -482, -390, -315, -256, -315, -390, -482, -630, -910, -1638, -4096,
];

/// Luma's interpolation filters by quarter sample (table 8-11).
pub(crate) const LUMA_TAPS: [[i8; 8]; 4] = [
    [0, 0, 0, 64, 0, 0, 0, 0],
    [-1, 4, -10, 58, 17, -5, 1, 0],
    [-1, 4, -11, 40, 40, -11, 4, -1],
    [0, 1, -5, 17, 58, -10, 4, -1],
];

/// Chroma's interpolation filters by eighth sample (table 8-12).
pub(crate) const CHROMA_TAPS: [[i8; 4]; 8] = [
    [0, 64, 0, 0],
    [-2, 58, 10, -2],
    [-4, 54, 16, -2],
    [-6, 46, 28, -4],
    [-4, 36, 36, -4],
    [-4, 28, 46, -6],
    [-2, 16, 54, -4],
    [-2, 10, 58, -2],
];

/// The deblocking filter's `tC′` by Q (table 8-12 of 8.7.2.5.3).
pub(crate) const TC: [u8; 54] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 3,
    3, 3, 3, 4, 4, 4, 5, 5, 6, 6, 7, 8, 9, 10, 11, 13, 14, 16, 18, 20, 22, 24,
];

/// The deblocking filter's `β′` by Q (the same table).
pub(crate) fn beta(q: i32) -> i32 {
    match q {
        ..16 => 0,
        16..=28 => q - 10,
        _ => 2 * q - 38,
    }
}
