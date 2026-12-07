//! How parametric stereo splits the lowest QMF subbands into hybrid bands, and the
//! parameter band every hybrid band and every other subband follows. Measured from
//! ffmpeg's decoder by `ps_hybrid_measure.py`, which wrote this file
//! (`docs/observations/aac-ps-hybrid.md`).

/// The prototypes the hybrid bands' filters are turned from: each tap's weight at 0
/// to 6 slots from its centre, the same either side; in the order the splits name
/// them. Tap 4 of the third was never observable: its hybrid bands come in pairs
/// whose tap 4 cancels, so it is 0; decorrelation shows it (`PS_HYBRID_P8_TAP_4`).
#[rustfmt::skip]
pub static PS_HYBRID_PROTOTYPES: [[f64; 7]; 5] = [
    [0.5000000024, 0.3059663040, 0.0000000010, -0.0729313980, -0.0000000020, 0.0189948765, -0.0000000002],
    [0.2500000012, 0.2327985529, 0.1648630345, 0.0777872409, 0.0000000026, -0.0487149796, -0.0590821122],
    [0.1250000003, 0.1179371056, 0.0988510824, 0.0726611470, 0.0000000000, 0.0227042062, 0.0074608351],
    [0.1250000011, 0.1222245218, 0.1030734362, 0.0841704331, 0.0541789163, 0.0375271552, 0.0156567488],
    [0.0833333370, 0.0810034810, 0.0742831396, 0.0639983112, 0.0514490813, 0.0381281068, 0.0408117491],
];

/// The split of the 10- and 20-band setups: subband, hybrid bands, prototype, whether turned
/// by complex steps of (2q + 1)/2Q of a turn per slot (else by q/2, real).
pub static PS_HYBRID_SPLIT_20: [(u8, u8, u8, bool); 3] =
    [(0, 8, 2, true), (1, 2, 0, false), (2, 2, 0, false)];

/// The split of the 34-band setups: subband, hybrid bands, prototype, whether turned
/// by complex steps of (2q + 1)/2Q of a turn per slot (else by q/2, real).
pub static PS_HYBRID_SPLIT_34: [(u8, u8, u8, bool); 5] = [
    (0, 12, 4, true),
    (1, 8, 3, true),
    (2, 4, 1, true),
    (3, 4, 1, true),
    (4, 4, 1, true),
];

/// The parameter band each hybrid band follows in the 10-band setups.
pub static PS_HYBRID_BANDS_10: [u8; 12] = [0, 0, 1, 1, 1, 1, 0, 0, 2, 2, 3, 3];

/// The parameter band each subband from 3 to 63 follows in the 10-band setups.
#[rustfmt::skip]
pub static PS_SUBBAND_BANDS_10: [u8; 61] = [4, 4, 5, 5, 6, 6, 7, 7, 7, 7, 7, 8, 8, 8, 8, 8, 8, 8, 8, 8, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9];

/// The parameter band each hybrid band follows in the 20-band setups.
pub static PS_HYBRID_BANDS_20: [u8; 12] = [0, 1, 2, 3, 3, 2, 1, 0, 5, 4, 6, 7];

/// The parameter band each subband from 3 to 63 follows in the 20-band setups.
#[rustfmt::skip]
pub static PS_SUBBAND_BANDS_20: [u8; 61] = [8, 9, 10, 11, 12, 13, 14, 14, 15, 15, 15, 16, 16, 16, 16, 17, 17, 17, 17, 17, 18, 18, 18, 18, 18, 18, 18, 18, 18, 18, 18, 18, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19];

/// The parameter band each hybrid band follows in the 34-band setups.
pub static PS_HYBRID_BANDS_34: [u8; 32] = [
    0, 1, 2, 3, 4, 5, 6, 6, 7, 2, 1, 0, 10, 10, 4, 5, 6, 7, 8, 9, 10, 11, 12, 9, 14, 11, 12, 13,
    14, 15, 16, 13,
];

/// The parameter band each subband from 5 to 63 follows in the 34-band setups.
#[rustfmt::skip]
pub static PS_SUBBAND_BANDS_34: [u8; 59] = [16, 17, 18, 19, 20, 21, 22, 22, 23, 23, 24, 24, 25, 25, 26, 26, 27, 27, 27, 28, 28, 28, 29, 29, 29, 30, 30, 30, 31, 31, 31, 31, 32, 32, 32, 32, 33, 33, 33, 33, 33, 33, 33, 33, 33, 33, 33, 33, 33, 33, 33, 33, 33, 33, 33, 33, 33, 33, 33];
