//! SBR's inverse filtering: the constants of its chirp factors. Measured from ffmpeg's decoder
//! by `sbr_invf_measure.py`, which wrote this file (`docs/observations/aac-sbr-invf.md`).

/// The chirp factor a noise band heads for, by its inverse filtering mode (row) and the mode
/// its last frame read (column).
pub const SBR_CHIRP_TARGETS: [[f32; 4]; 4] = [
    [0.0000, 0.6000, 0.0000, 0.0000],
    [0.6000, 0.7500, 0.7500, 0.7500],
    [0.9000, 0.9000, 0.9000, 0.9000],
    [0.9800, 0.9800, 0.9800, 0.9800],
];

/// The share of the way to a lower target a chirp factor moves in one frame.
pub const SBR_CHIRP_FALLING: f32 = 0.75000;

/// The share of the way to a target at or above it a chirp factor moves in one frame.
pub const SBR_CHIRP_RISING: f32 = 0.90625;

/// A chirp factor below this becomes 0. No factor a stream can reach lies between 0.0153125
/// and 0.0371704, so any floor between them gives the same output; this is their midpoint.
pub const SBR_CHIRP_FLOOR: f32 = 0.0262;
