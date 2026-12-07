//! How SBR fills its range with copies of the core's subbands.
//! Measured from ffmpeg's and Apple's AudioToolbox decoders by `sbr_patch_measure.py`, which wrote
//! this file (`docs/observations/aac-sbr-patches.md`).

/// The subband the first copies aim for, by core sample rate index; 64 where only
/// the end of SBR's range is aimed for, 0 where none was measured.
pub const SBR_PATCH_GOAL: [u8; 13] = [0, 0, 0, 21, 23, 32, 43, 46, 64, 64, 64, 64, 0];

/// The most copies SBR's range may take, counting a short last one.
pub const SBR_MAX_PATCHES: usize = 6;
