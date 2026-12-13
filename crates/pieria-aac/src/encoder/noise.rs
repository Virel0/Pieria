//! Noise bands (perceptual noise substitution): a band whose lines are noise-like can be sent
//! as its energy alone, which the decoder fills with random lines
//! (`docs/observations/aac-decoding.md`, "Noise bands"). Where bits are short, such a band would
//! otherwise be coded so coarsely that it drops in and out from frame to frame, or left at zero:
//! a hole the ear hears where a measure of noise counts little.

use super::analysis::Band;

/// The lowest frequency a noise band starts at, hertz: below it, voiced sounds' harmonics.
const FROM_HZ: f64 = 4000.0;

/// The most tonality (`psycho.rs`, 0 for noise and 1 for a tone) a noise band may have.
const MOST_TONAL: f32 = 0.3;

/// The signal-to-noise ratio below which a noise-like band is sent as noise rather than coded,
/// dB: coded any coarser, its few values left are heard as tones coming and going.
const BELOW_DB: f32 = 6.0;

/// The first line of a long window at sample rate `rate` that a noise band may start at.
pub(crate) fn lowest_line(rate: f64) -> usize {
    (FROM_HZ / (rate / 2.0) * 1024.0).ceil() as usize
}

/// Whether a band of tonality `tonal` may be noise.
pub(crate) fn noise_like(tonal: f32) -> bool {
    tonal <= MOST_TONAL
}

/// Whether `band` is sent as noise when its allowed noise is raised by `raised` steps of 1.5 dB:
/// where it may be noise, is heard above its mask, and coding it would leave less than
/// [`BELOW_DB`] between it and its noise.
pub(crate) fn substitute(band: &Band, raised: f32) -> bool {
    band.noisy
        && raised > 0.0
        && band.own > 0.0
        && band.energy > band.allowed
        && band.allowed * 10f32.powf(0.15 * raised + 0.1 * BELOW_DB) >= band.energy
}

/// The noise energy the decoder reads for a band whose lines' squares sum to `energy`:
/// 190 + 2 log2(energy), rounded.
pub(crate) fn level(energy: f32) -> i32 {
    (190.0 + 2.0 * energy.max(1e-30).log2()).round() as i32
}
