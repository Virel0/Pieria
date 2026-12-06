//! Finding stretches of silence in decoded audio, as ffmpeg's `silencedetect` filter reports
//! them (`docs/observations/silence.md`): a sample is silent when every channel's magnitude
//! is below the noise level, and a run of silent samples at least the minimum duration long is
//! a silence, from its first silent sample to the first sample that isn't, or the stream's end.
//!
//! Floats are compared with the noise level as it is. Integers are compared with it as ffmpeg's
//! filter compares them, at the width ffmpeg's decoders hand them out: samples of up to 16 bits
//! as 16-bit ones, wider ones as 32-bit ones, each moved up to the top of that width, against
//! the noise level times that width's largest value, rounded down.

#![forbid(unsafe_code)]

use pieria_core::Error;
use pieria_core::audio::{Block, FloatBlock};

/// A silence, in samples per channel from the stream's start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Silence {
    /// Its first silent sample.
    pub start: u64,
    /// The first sample after it, or the stream's length where it runs to the end.
    pub end: u64,
}

/// Finds silences in a stream, a block at a time.
#[derive(Debug, Clone)]
pub struct Detector {
    noise: f64,
    /// The fewest silent samples in a row that make a silence.
    shortest: u64,
    /// Samples per channel seen so far.
    at: u64,
    /// Where the current run of silent samples started, if one is running.
    run: Option<u64>,
    found: Vec<Silence>,
}

impl Detector {
    /// A detector of silences quieter than `noise` (a fraction of full scale, above 0) lasting
    /// at least `seconds`, in a stream at `sample_rate`: at least `seconds × rate` samples,
    /// rounded down, which must come to one or more.
    pub fn new(noise: f64, seconds: f64, sample_rate: u32) -> Result<Self, Error> {
        let shortest = (seconds * f64::from(sample_rate)).floor();
        if !(noise > 0.0 && noise.is_finite()) || !(1.0..1e15).contains(&shortest) {
            return Err(Error::Invalid {
                at: 0,
                what: "a noise level or a duration silence can't be found with",
            });
        }
        Ok(Self {
            noise,
            shortest: shortest as u64,
            at: 0,
            run: None,
            found: Vec::new(),
        })
    }

    /// Takes a block of integer samples.
    pub fn integers(&mut self, block: &Block<'_>) {
        let bits = u32::from(block.bits_per_sample).clamp(1, 32);
        let width = if bits > 16 { 32 } else { 16 };
        let up = width - bits;
        let largest = if width == 32 {
            f64::from(i32::MAX)
        } else {
            f64::from(i16::MAX)
        };
        let threshold = (self.noise * largest).floor().min(u32::MAX as f64) as u32;
        self.feed(block.len, usize::from(block.channels), |c, i| {
            let s = block.samples.get(c * block.len + i).copied().unwrap_or(0);
            s.wrapping_shl(up).unsigned_abs() < threshold
        });
    }

    /// Takes a block of float samples.
    pub fn floats(&mut self, block: &FloatBlock<'_>) {
        let noise = self.noise;
        self.feed(block.len, usize::from(block.channels), |c, i| {
            let s = block.samples.get(c * block.len + i).copied().unwrap_or(0.0);
            f64::from(s).abs() < noise
        });
    }

    /// Runs over `len` samples of `channels` channels, `quiet(channel, sample)` saying whether
    /// a channel's sample is below the noise level.
    fn feed(&mut self, len: usize, channels: usize, quiet: impl Fn(usize, usize) -> bool) {
        for i in 0..len {
            let silent = (0..channels.max(1)).all(|c| quiet(c, i));
            let n = self.at + i as u64;
            match (silent, self.run) {
                (true, None) => self.run = Some(n),
                (false, Some(start)) => {
                    self.close(start, n);
                    self.run = None;
                }
                _ => {}
            }
        }
        self.at += len as u64;
    }

    fn close(&mut self, start: u64, end: u64) {
        if end - start >= self.shortest {
            self.found.push(Silence { start, end });
        }
    }

    /// The silences found, a run still going at the end of the stream ending there.
    pub fn finish(mut self) -> Vec<Silence> {
        if let Some(start) = self.run.take() {
            self.close(start, self.at);
        }
        self.found
    }
}

/// A noise level from `silencedetect`'s forms: a fraction of full scale (`0.001`) or decibels
/// (`-60dB`).
pub fn noise_level(text: &str) -> Option<f64> {
    let text = text.trim();
    let value = match text.strip_suffix("dB").or_else(|| text.strip_suffix("db")) {
        Some(db) => f64::powf(10.0, db.trim().parse::<f64>().ok()? / 20.0),
        None => text.parse().ok()?,
    };
    (value > 0.0 && value.is_finite()).then_some(value)
}

#[cfg(test)]
mod tests;
