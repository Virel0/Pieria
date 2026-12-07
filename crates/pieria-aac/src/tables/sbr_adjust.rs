//! SBR's envelope adjustment: the energy each envelope value asks for, the limiter
//! and the smoothing of gains over slots.
//! Measured from ffmpeg's and Apple's AudioToolbox decoders by `sbr_adjust_measure.py`, which wrote
//! this file (`docs/observations/aac-sbr-adjust.md`).

/// An envelope value v asks each subband for an energy of 2^(v / 2 - this) per slot in 1.5 dB
/// steps, 2^(v - this) in 3 dB steps, on the scale of the QMF banks (`sbr_qmf.rs`).
pub const SBR_ENVELOPE_SHIFT: i32 = 31;

/// The most a gain may be, over its limiter band's own, by limiter_gains 0 to 2 (-3, 0 and
/// +3 dB); limiter_gains 3 sets no limit.
pub const SBR_LIMITS: [f32; 3] = [0.70794576, 1.0, 1.4125376];

/// The most the limiter raises a limiter band's gains by (+4 dB), to make up the
/// energy it held back.
pub const SBR_LIMITER_BOOST: f32 = 1.5848932;

/// Limiter band edges closer than this many octaves merge, by limiter_bands 1 to 3;
/// limiter_bands 0 sets one band over the range.
pub const SBR_LIMITER_OCTAVES: [f32; 3] = [0.4108314, 0.24451904, 0.16288508];

/// With smoothing on, a slot's gain is the sum of these times the gains of that slot
/// and the four before it, newest first.
pub const SBR_SMOOTHING: [f32; 5] = [0.33333334, 0.30150282, 0.2181695, 0.11516383, 0.0318305];
