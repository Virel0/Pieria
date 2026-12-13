//! The matrices a block header may give, and applying them. US 6,611,212 describes primitive
//! matrices: each replaces one channel by a sum of all channels with coefficients from −2 to 2,
//! 14 fractional bits, rounded to a quantisation step, with an optional bypassed bit and dither
//! channels as inputs. The layout of the matrix block, its two forms and the rounding were
//! observed with ffmpeg as a black box (`docs/observations/truehd-decoding.md`, "Block layout"
//! and "Matrices").

use pieria_bits::BitReader;
use pieria_core::Error;

use crate::noise;
use crate::params::signed;
use crate::restart::{MAX_CHANNELS, Restart};

/// The most inputs a matrix takes: every matrix channel and the two dither channels.
pub(crate) const MAX_INPUTS: usize = MAX_CHANNELS + 2;
/// The most matrices a block header may give, from its 4-bit count.
pub(crate) const MAX_MATRICES: usize = 15;
/// The fractional bits every coefficient is scaled to.
const FRACTION: u32 = 14;
/// The most samples per channel an access unit holds (160 at 176.4 and 192 kHz).
pub(crate) const MAX_FRAME: usize = 160;

/// One matrix.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Matrix {
    /// The channel it replaces.
    pub(crate) channel: usize,
    /// Whether each sample carries a bit added after the rounding.
    pub(crate) bypass: bool,
    /// The coefficients of the matrix channels, then of the two dither channels, with 14
    /// fractional bits.
    pub(crate) coefs: [i32; MAX_INPUTS],
    /// The noise shift (substreams with the restart sync word 0x31EB).
    pub(crate) noise_shift: u32,
}

/// The matrices of a substream, in the order they are applied.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Matrices {
    /// How many.
    pub(crate) count: usize,
    /// The matrices, `count` of them used.
    pub(crate) list: [Matrix; MAX_MATRICES],
}

impl Matrices {
    /// The matrices in use.
    pub(crate) fn used(&self) -> &[Matrix] {
        self.list.get(..self.count).unwrap_or_default()
    }
}

/// Reads a matrix block, after the flag that announces it, for a substream with `restart`'s
/// channels and kind.
pub(crate) fn read(r: &mut BitReader<'_>, restart: &Restart) -> Result<Matrices, Error> {
    let count = r.read_bits(4)? as usize;
    let channels = restart.max_matrix_channel + 1;
    let inputs = channels + if restart.dither { 2 } else { 0 };
    let mut matrices = Matrices {
        count,
        ..Matrices::default()
    };
    for matrix in matrices.list.iter_mut().take(count) {
        matrix.channel = r.read_bits(4)? as usize;
        let fraction = r.read_bits(4)? as u32;
        if matrix.channel >= channels {
            return Err(invalid(
                "a TrueHD matrix of a channel the substream doesn't have",
            ));
        }
        if fraction > FRACTION {
            return Err(invalid("a TrueHD matrix of more than 14 fractional bits"));
        }
        matrix.bypass = r.read_bit()?;
        for coef in matrix.coefs.iter_mut().take(inputs) {
            if r.read_bit()? {
                *coef = signed(r.read_bits(fraction + 2)?, fraction + 2) << (FRACTION - fraction);
            }
        }
        if !restart.dither {
            matrix.noise_shift = r.read_bits(4)? as u32;
        }
    }
    Ok(matrices)
}

/// What applying a substream's matrices to a block needs besides the samples.
pub(crate) struct Inputs<'a> {
    /// The substream's restart header.
    pub(crate) restart: &'a Restart,
    /// Each channel's quantisation step.
    pub(crate) quant: &'a [u32; MAX_CHANNELS],
    /// For each sample of the access unit, the bypassed bits, one per matrix in order.
    pub(crate) bypass: &'a [u16; MAX_FRAME],
    /// The access unit's noise values (restart sync word 0x31EB).
    pub(crate) noise: &'a [i32; noise::MAX_NOISE],
    /// How many noise values the access unit drew.
    pub(crate) noise_len: usize,
}

/// Applies `matrices` to samples `from..to` of the access unit in `channels`, moving the dither
/// register `seed` on by one step a sample in substreams with dither. A matrix's samples
/// depend on each other's channels only at the same sample, so each matrix is applied to the
/// whole block before the next, a channel at a time, skipping the coefficients that are zero.
pub(crate) fn apply(
    matrices: &Matrices,
    channels: &mut [[i32; MAX_FRAME]; MAX_CHANNELS],
    (from, to): (usize, usize),
    inputs: &Inputs<'_>,
    seed: &mut u32,
) -> Result<(), Error> {
    let restart = inputs.restart;
    let width = restart.max_matrix_channel + 1;
    let count = matrices.count;
    let n = to.saturating_sub(from);
    let mut dither = [[0i32; MAX_FRAME]; 2];
    if restart.dither {
        let [a, b] = &mut dither;
        for (a, b) in a.iter_mut().zip(b.iter_mut()).take(n) {
            let (x, y) = noise::dither(seed);
            (*a, *b) = (x << restart.dither_shift, y << restart.dither_shift);
        }
    }
    let bypass = inputs.bypass.get(from..to).unwrap_or_default();
    let mut sums = [0i64; MAX_FRAME];
    for (k, m) in matrices.used().iter().enumerate() {
        let sums = sums.get_mut(..n).unwrap_or_default();
        sums.fill(0);
        let block = channels.iter().map(|c| c.get(from..to).unwrap_or_default());
        let dithers = dither.iter().map(|d| d.get(..n).unwrap_or_default());
        let rows = block.take(width).chain(dithers);
        let extra = m.coefs.get(width..width + 2).unwrap_or_default();
        for (&coef, row) in m.coefs.iter().take(width).chain(extra).zip(rows) {
            if coef == 0 {
                continue;
            }
            for (sum, &sample) in sums.iter_mut().zip(row) {
                *sum += i64::from(coef) * i64::from(sample);
            }
        }
        if m.noise_shift > 0 {
            for (i, sum) in (from..to).zip(sums.iter_mut()) {
                let at = noise::index(k, count, i, inputs.noise_len);
                let t = inputs.noise.get(at).copied().unwrap_or(0);
                *sum += i64::from(t) << (m.noise_shift + 7);
            }
        }
        let q = inputs.quant.get(m.channel).copied().unwrap_or(0);
        let out = channels
            .get_mut(m.channel)
            .and_then(|c| c.get_mut(from..to))
            .unwrap_or_default();
        let mut fits = true;
        for ((sample, &sum), &bits) in out.iter_mut().zip(sums.iter()).zip(bypass) {
            let value = ((sum >> FRACTION) >> q << q) + i64::from((bits >> k) & 1);
            fits &= i32::try_from(value).is_ok();
            *sample = value as i32;
        }
        if !fits {
            return Err(invalid("a TrueHD matrix whose sum runs past 32 bits"));
        }
    }
    Ok(())
}

fn invalid(what: &'static str) -> Error {
    Error::Invalid { at: 0, what }
}

#[cfg(test)]
mod tests;
