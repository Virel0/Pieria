//! ReplayGain 2.0: the gain that brings a track or album to the reference loudness, and the peak
//! a player limits by.

use crate::Loudness;

/// ReplayGain 2.0's reference loudness, in LUFS.
pub const REFERENCE_LUFS: f64 = -18.0;

/// A track's or album's ReplayGain values, as Melete writes them into tags.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReplayGain {
    /// The gain in dB that brings the integrated loudness to [`REFERENCE_LUFS`].
    pub gain_db: f64,
    /// The true peak as a fraction of full scale, above 1 when the audio clips: never below
    /// the sample peak, so a player that keeps it under 1 never clips.
    pub peak: f64,
}

impl ReplayGain {
    /// The gain and peak of what `loudness` measured: a track's from [`Meter::loudness`], an
    /// album's from [`Meter::album`]. None when it has no integrated loudness (too short or
    /// silent) or no peak. A host may leave out short tracks first, as Melete leaves out those
    /// under 3 s.
    ///
    /// [`Meter::loudness`]: crate::Meter::loudness
    /// [`Meter::album`]: crate::Meter::album
    pub fn of(loudness: &Loudness) -> Option<Self> {
        let integrated = loudness.integrated?;
        let peak = loudness.true_peak?;
        Some(Self {
            gain_db: REFERENCE_LUFS - integrated,
            peak: 10f64.powf(peak / 20.0),
        })
    }
}

#[cfg(test)]
mod tests;
