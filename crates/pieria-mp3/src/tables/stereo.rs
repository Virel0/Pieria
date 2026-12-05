//! MP3's joint stereo constants, measured from two black-box decoders by
//! `measure_stereo.py`, which wrote this file (`docs/observations/mp3-stereo.md`).

/// Mid/side: left = (mid + side) k, right = (mid - side) k; k measured within 5e-08 of
/// 1/sqrt(2).
pub(crate) const MID_SIDE: f64 = std::f64::consts::FRAC_1_SQRT_2;

/// MPEG-1 intensity stereo: (left, right) from the mid by position 0 to 6, measured within
/// 1e-5 of tan(p pi / 12) / (1 + tan(p pi / 12)) and 1 / (1 + tan(p pi / 12)).
pub(crate) static INTENSITY: [(f64, f64); 7] = [
    (0.000000000, 1.000000000),
    (0.211324865, 0.788675135),
    (0.366025404, 0.633974596),
    (0.500000000, 0.500000000),
    (0.633974596, 0.366025404),
    (0.788675135, 0.211324865),
    (1.000000000, 0.000000000),
];

/// MPEG-2 and 2.5 intensity stereo: (left, right) as steps of 2^-1/4, by `scalefac_compress`'s
/// lowest bit and position, as ffmpeg's decoder gives them: positions from 16 aren't
/// intensity stereo (AudioToolbox's continues the ratios, and takes a band's largest
/// position as none).
#[rustfmt::skip]
pub(crate) static INTENSITY_LSF: [[(u8, u8); 16]; 2] = [
    [(0, 0), (1, 0), (0, 1), (2, 0), (0, 2), (3, 0), (0, 3), (4, 0), (0, 4), (5, 0), (0, 5), (6, 0), (0, 6), (7, 0), (0, 7), (8, 0)],
    [(0, 0), (2, 0), (0, 2), (4, 0), (0, 4), (6, 0), (0, 6), (8, 0), (0, 8), (10, 0), (0, 10), (12, 0), (0, 12), (14, 0), (0, 14), (16, 0)],
];
