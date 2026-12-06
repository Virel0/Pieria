//! A feed-forward dynamic range compressor for decoded audio, with the behaviour ffmpeg's
//! `acompressor` filter shows (`docs/observations/compressor.md`), written from general
//! signal-processing practice (`docs/decisions/compressor.md`):
//!
//! - **Detection:** each sample's level is the mean of its channels' magnitudes; its square
//!   feeds a one-pole smoother that rises with the attack's coefficient and falls with the
//!   release's, `1 / (time in ms × rate / 4000)`, at most 1. The square root of the smoothed
//!   value is the level the gain follows (RMS).
//! - **Gain:** below the threshold the signal passes; above it, each decibel over comes out as
//!   1 / ratio of a decibel; between, over a knee of `knee` (a factor, 2.82843 being 9 dB)
//!   centred on the threshold, the curve bends smoothly from one to the other (the quadratic
//!   soft knee).
//! - **Output:** every channel times the gain and the make-up gain.

#![forbid(unsafe_code)]

use pieria_core::Error;

/// The compressor's settings, as `acompressor` names them; levels and gains are factors.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    /// Where compression starts, as a level from 0 to 1.
    pub threshold: f64,
    /// How many decibels over the threshold come out as one, at least 1.
    pub ratio: f64,
    /// How fast the detected level rises, in milliseconds.
    pub attack_ms: f64,
    /// How fast it falls, in milliseconds.
    pub release_ms: f64,
    /// The gain after compression.
    pub makeup: f64,
    /// The knee's width, as a factor of level around the threshold.
    pub knee: f64,
}

impl Settings {
    /// `acompressor`'s defaults.
    pub const DEFAULT: Self = Self {
        threshold: 0.125,
        ratio: 2.0,
        attack_ms: 20.0,
        release_ms: 250.0,
        makeup: 1.0,
        knee: 2.828_43,
    };
}

/// A compressor running over one stream.
#[derive(Debug, Clone)]
pub struct Compressor {
    settings: Settings,
    attack: f64,
    release: f64,
    /// The smoothed square of the level.
    envelope: f64,
    /// The threshold and the knee's ends, as natural logarithms of level.
    threshold: f64,
    /// The square of the knee's start, as a level.
    below: f64,
    knee_start: f64,
    knee_end: f64,
}

impl Compressor {
    /// A compressor with `settings` for a stream at `sample_rate`. Invalid for settings out of
    /// `acompressor`'s ranges: a threshold from 0 (excluded) to 1, a ratio from 1 to 20, times
    /// from 0.01 to 9000 ms, a make-up gain from 1 to 64 and a knee from 1 to 8.
    pub fn new(settings: Settings, sample_rate: u32) -> Result<Self, Error> {
        let s = &settings;
        let valid = s.threshold > 0.0
            && s.threshold <= 1.0
            && (1.0..=20.0).contains(&s.ratio)
            && (0.01..=9000.0).contains(&s.attack_ms)
            && (0.01..=9000.0).contains(&s.release_ms)
            && (1.0..=64.0).contains(&s.makeup)
            && (1.0..=8.0).contains(&s.knee)
            && sample_rate > 0;
        if !valid {
            return Err(Error::Invalid {
                at: 0,
                what: "compressor settings out of range",
            });
        }
        let per_ms = f64::from(sample_rate) / 4000.0;
        let threshold = s.threshold.ln();
        let half_knee = s.knee.sqrt().ln();
        Ok(Self {
            settings,
            attack: (1.0 / (s.attack_ms * per_ms)).min(1.0),
            release: (1.0 / (s.release_ms * per_ms)).min(1.0),
            envelope: 0.0,
            threshold,
            below: (2.0 * (threshold - half_knee)).exp(),
            knee_start: threshold - half_knee,
            knee_end: threshold + half_knee,
        })
    }

    /// The gain for a detected level whose square is `square`.
    fn gain(&self, square: f64) -> f64 {
        // Below the knee, without a logarithm: most quiet stretches end here.
        if square <= self.below {
            return 1.0;
        }
        // Held within floats' range, so a level past it can't make the logarithm infinite.
        let x = f64::from(0.5 * (square.min(f64::from(f32::MAX)) as f32).ln());
        if x < self.knee_start {
            return 1.0;
        }
        let slope = 1.0 / self.settings.ratio - 1.0;
        // A knee of 1 has no width: the curve bends at the threshold.
        let reduction = if x > self.knee_end || self.knee_end <= self.knee_start {
            slope * (x - self.threshold)
        } else {
            let over = x - self.knee_start;
            slope * over * over / (2.0 * (self.knee_end - self.knee_start))
        };
        f64::from((reduction as f32).exp())
    }

    /// Compresses `samples`, `channels` planar channels of `len` samples each, in place.
    pub fn process(&mut self, samples: &mut [f32], channels: usize, len: usize) {
        let channels = channels.max(1);
        let len = len.min(samples.len() / channels);
        // Each sample's level, the channels' magnitudes summed, then its gain, in place.
        let mut gains = vec![0f64; len];
        for channel in samples.chunks(len.max(1)).take(channels) {
            for (g, &x) in gains.iter_mut().zip(channel) {
                *g += f64::from(x).abs();
            }
        }
        let makeup = self.settings.makeup;
        let mean = 1.0 / channels as f64;
        for g in &mut gains {
            let level = *g * mean;
            let square = level * level;
            let k = if square > self.envelope {
                self.attack
            } else {
                self.release
            };
            self.envelope += (square - self.envelope) * k;
            *g = self.gain(self.envelope) * makeup;
        }
        for channel in samples.chunks_mut(len.max(1)).take(channels) {
            for (x, &g) in channel.iter_mut().zip(&gains) {
                *x = (f64::from(*x) * g) as f32;
            }
        }
    }
}

/// Settings from `acompressor`'s option string, `threshold=…:ratio=…:attack=…:release=…:
/// makeup=…:knee=…` in any order and any subset, the rest at their defaults; none for other
/// options or values that aren't numbers.
pub fn parse(options: &str) -> Option<Settings> {
    let mut s = Settings::DEFAULT;
    for part in options.split(':').filter(|p| !p.is_empty()) {
        let (key, value) = part.split_once('=')?;
        let value: f64 = value.trim().parse().ok()?;
        match key.trim() {
            "threshold" => s.threshold = value,
            "ratio" => s.ratio = value,
            "attack" => s.attack_ms = value,
            "release" => s.release_ms = value,
            "makeup" => s.makeup = value,
            "knee" => s.knee = value,
            _ => return None,
        }
    }
    Some(s)
}

#[cfg(test)]
mod tests;
