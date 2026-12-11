//! The matrices of the substream that completes a presentation, applied to the channels every
//! substream of it decoded, then the output shifts. A primitive matrix replaces one channel by
//! the sum of all of them times its coefficients (US 6,611,212, figure 8): the sum, with 14
//! fractional bits, is rounded down to the channel's quantisation step, and a bypassed bit is
//! added. Substreams with dither add two dither channels with coefficients of their own;
//! substreams without add noise from a table. Rounding, the order of the steps and the noise
//! were observed (`docs/observations/truehd-decoding.md`).

use pieria_core::Error;

use crate::block::{HISTORY, Lane, MAX_FRAME};
use crate::noise::{self, MAX_NOISE};
use crate::params::Params;
use crate::restart::{MAX_CHANNELS, Restart};

/// The noise or dither a substream's matrices draw on.
#[derive(Debug, Clone)]
pub(crate) struct Randomness {
    /// The register, seeded by each restart header.
    pub(crate) seed: u32,
    /// The access unit's noise, in substreams without dither.
    pub(crate) noise: [i32; MAX_NOISE],
    /// How many noise values the access unit drew.
    pub(crate) noise_len: usize,
}

impl Default for Randomness {
    fn default() -> Self {
        Self {
            seed: 0,
            noise: [0; MAX_NOISE],
            noise_len: 1,
        }
    }
}

impl Randomness {
    /// Draws an access unit's noise for a unit of `frame` samples: the next power of two of
    /// values (observed: 64, 128 and 256 at 48, 96 and 192 kHz).
    pub(crate) fn draw(&mut self, frame: usize) {
        let len = frame.next_power_of_two().min(MAX_NOISE);
        noise::fill(&mut self.seed, &mut self.noise, len);
        self.noise_len = len;
    }
}

/// Applies the matrices and output shifts of `params` to samples `at` to `at + len` of the
/// access unit: the channels' samples from `lanes`, the bypassed bits from `bypass`, the
/// results into `out`, one row per matrix channel. A channel that leaves 32 bits within the
/// matrices, or 24 bits at the end, is an error: a lossless stream of 24-bit samples never does.
pub(crate) fn apply(
    params: &Params,
    restart: &Restart,
    random: &mut Randomness,
    span: (usize, usize),
    lanes: &[Lane; MAX_CHANNELS],
    bypass: &[u16; MAX_FRAME],
    out: &mut [[i32; MAX_FRAME]; MAX_CHANNELS],
) -> Result<(), Error> {
    let (at, len) = span;
    let channels = restart.max_matrix_channel + 1;
    let matrices = params.matrices();
    for i in at..at + len {
        let mut x = [0i64; MAX_CHANNELS];
        for (x, lane) in x.iter_mut().zip(lanes).take(channels) {
            *x = i64::from(lane.samples.get(HISTORY + i).copied().unwrap_or(0));
        }
        let dither = if restart.dither {
            let (a, b) = noise::dither(&mut random.seed);
            let shift = restart.dither_shift;
            (i64::from(a) << shift, i64::from(b) << shift)
        } else {
            (0, 0)
        };
        let bits = bypass.get(i).copied().unwrap_or(0);
        for (m, matrix) in matrices.iter().enumerate() {
            let mut acc: i64 = matrix
                .coeffs
                .iter()
                .zip(&x)
                .take(channels)
                .map(|(c, v)| i64::from(*c) * v)
                .sum();
            if restart.dither {
                let dither_coeffs = matrix.coeffs.get(channels..).unwrap_or_default();
                if let [a, b, ..] = dither_coeffs {
                    acc += i64::from(*a) * dither.0 + i64::from(*b) * dither.1;
                }
            } else if matrix.noise_shift > 0 {
                let index = noise::index(m, matrices.len(), i, random.noise_len);
                let value = random.noise.get(index).copied().unwrap_or(0);
                acc += i64::from(value) << (matrix.noise_shift + 7);
            }
            let step = params.quant_step.get(matrix.out).copied().unwrap_or(0);
            let rounded = (acc >> 14) & !((1i64 << step) - 1);
            let value = rounded + i64::from((bits >> m) & 1);
            if i32::try_from(value).is_err() {
                return Err(out_of_range());
            }
            if let Some(slot) = x.get_mut(matrix.out) {
                *slot = value;
            }
        }
        for ((row, x), shift) in out
            .iter_mut()
            .zip(x)
            .zip(params.output_shift)
            .take(channels)
        {
            let value = x << shift;
            if !(-(1 << 23)..1 << 23).contains(&value) {
                return Err(out_of_range());
            }
            if let Some(slot) = row.get_mut(i) {
                *slot = value as i32;
            }
        }
    }
    Ok(())
}

fn out_of_range() -> Error {
    Error::Invalid {
        at: 0,
        what: "a TrueHD sample out of range",
    }
}

#[cfg(test)]
mod tests;
