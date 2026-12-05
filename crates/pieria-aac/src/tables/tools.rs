//! The rest of AAC's measured constants: TNS coefficients and the windows' parameters.
//! Measured from ffmpeg's and Apple's AudioToolbox decoders by `measure.py`, which wrote this
//! file (`docs/observations/aac-tables.md`).

/// TNS reflection coefficients for 3-bit indexes, from index -4 up:
/// sin(i pi / 7) for i above 0, sin(i pi / 9) below.
#[rustfmt::skip]
pub static TNS_3: [f32; 8] = [
    -0.9848077, -0.8660254, -0.64278764, -0.34202015, 0.0, 0.43388373, 0.7818315, 0.9749279,
];

/// TNS reflection coefficients for 4-bit indexes, from index -8 up:
/// sin(i pi / 15) for i above 0, sin(i pi / 17) below.
#[rustfmt::skip]
pub static TNS_4: [f32; 16] = [
    -0.99573416, -0.96182567, -0.8951633, -0.7980172, -0.6736956, -0.52643216, -0.36124167, -0.18374951,
    0.0, 0.20791169, 0.40673664, 0.58778524, 0.7431448, 0.8660254, 0.95105654, 0.9945219,
];

/// The Kaiser-Bessel-derived windows' alpha: long (2048 samples), short (256).
pub const KBD_ALPHA: (f64, f64) = (4.0, 6.0);
