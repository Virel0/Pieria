//! SBR's frequency bands: where its range starts and stops at each core rate, and the
//! constants of the rules that place its bands.
//! Measured from ffmpeg's and Apple's AudioToolbox decoders by `sbr_freq_measure.py`, which wrote
//! this file (`docs/observations/aac-sbr-bands.md`).

/// The first QMF subband of SBR's range, by core sample rate index and start field;
/// None where no header at the rate decoded in both, 0 where that start didn't.
#[rustfmt::skip]
pub static SBR_START: [Option<[u8; 16]>; 13] = [
    None,
    None,
    None,
    Some([5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 16, 18, 20, 23, 27, 31]),
    Some([5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 16, 18, 20, 23, 27, 31]),
    Some([6, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 19, 21, 23, 26, 30]),
    Some([7, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 20, 22, 24, 27, 31]),
    Some([8, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 21, 23, 25, 28, 32]),
    Some([10, 12, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 25, 27, 29, 32]),
    Some([11, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 25, 27, 29, 32]),
    Some([12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 26, 28, 30]),
    Some([16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31]),
    None,
];

/// The QMF subband after SBR's range, by core sample rate index and stop field below
/// 14; None where no header at the rate decoded in both, 0 where that stop didn't.
#[rustfmt::skip]
pub static SBR_STOP: [Option<[u8; 14]>; 13] = [
    None,
    None,
    None,
    Some([13, 15, 17, 19, 21, 24, 27, 31, 35, 39, 44, 50, 57, 0]),
    Some([15, 17, 19, 21, 23, 26, 29, 33, 37, 41, 46, 51, 57, 0]),
    Some([20, 22, 24, 26, 28, 31, 34, 37, 41, 45, 49, 54, 59, 0]),
    Some([21, 23, 25, 27, 29, 32, 35, 38, 41, 45, 49, 54, 59, 0]),
    Some([23, 25, 27, 29, 31, 34, 37, 40, 43, 47, 51, 55, 59, 64]),
    Some([32, 34, 36, 38, 40, 42, 44, 46, 49, 52, 55, 58, 61, 64]),
    Some([32, 34, 36, 38, 40, 42, 44, 46, 49, 52, 55, 58, 61, 64]),
    Some([35, 36, 38, 40, 42, 44, 46, 48, 50, 52, 55, 58, 61, 64]),
    Some([48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 58, 60, 62, 64]),
    None,
];

/// Bands an octave in the master table, by frequency scale 1 to 3.
pub const SBR_BANDS_PER_OCTAVE: [u8; 3] = [12, 10, 8];

/// The ratio of SBR's stop to its start past which the master table has two regions.
pub const SBR_TWO_REGIONS: f64 = 2.245;

/// How much wider the second region's bands are with the alter scale.
pub const SBR_ALTER_WARP: f64 = 1.3;

/// Noise floor bands an octave, by noise bands field.
pub const SBR_NOISE_BANDS_PER_OCTAVE: [f32; 4] = [0.25, 1.0, 2.0, 3.0];

/// The most QMF subbands SBR's range may span, by core sample rate index; 0 where
/// none was measured.
pub const SBR_MAX_SUBBANDS: [u8; 13] = [0, 0, 0, 32, 32, 32, 32, 35, 48, 48, 48, 48, 0];

/// The highest QMF subband SBR's range may start at, after the crossover.
pub const SBR_MAX_FIRST: u8 = 32;
