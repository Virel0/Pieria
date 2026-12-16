//! A hybrid file's correction file (`docs/observations/wavpack-hybrid.md`): for each block, the
//! rest of each residual within the range the main block left it in, the noise shaping to undo
//! with its state, and the extra bitstream of 32-bit integers' and floats' low bits.

use pieria_core::Error;

use crate::bits::Bits;
use crate::header::flag;
use crate::hybrid::exp2;

/// What a correction block holds for its main block.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Correction<'a> {
    /// The rest of each residual (sub-block 0xB).
    pub(crate) bitstream: &'a [u8],
    /// Noise shaping's state (sub-block 0x7).
    pub(crate) shaping: Option<&'a [u8]>,
    /// The extra bitstream of 32-bit integers' and floats' low bits (sub-block 0xC).
    pub(crate) extra: Option<&'a [u8]>,
    /// The extra bitstream of 32-bit integers sent within a window of significant bits
    /// (sub-block 0x2C), as `wavpack --optimize-int32` writes it.
    pub(crate) windowed: Option<&'a [u8]>,
    /// The checksum of the lossless samples.
    pub(crate) crc: u32,
}

/// Noise shaping's state, a channel each: the last error, the weight in 1024ths in the top 16
/// bits, and what each sample adds to the weight.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Shaping {
    error: [i32; 2],
    weight: [i32; 2],
    step: [i32; 2],
    /// Whether a negative weight shapes the total error (flag bit 29).
    feedback: bool,
}

impl Shaping {
    /// The state sub-block 0x7 (`data`) starts: for each channel the last error, negated, and
    /// the weight, as logarithms; then optionally each weight's step.
    pub(crate) fn new(data: &[u8], flags: u32, stereo: bool) -> Self {
        let (words, _) = data.as_chunks::<2>();
        let word = |i: usize| {
            words
                .get(i)
                .map_or(0, |&w| i32::from(i16::from_le_bytes(w)))
        };
        let step = |i: usize| {
            words
                .get(i)
                .map_or(0, |&w| exp2(i32::from(i16::from_le_bytes(w))))
        };
        let (error, weight, steps) = if stereo {
            (
                [exp2(word(0)).wrapping_neg(), exp2(word(2)).wrapping_neg()],
                [exp2(word(1)), exp2(word(3))],
                [step(4), step(5)],
            )
        } else {
            (
                [exp2(word(0)).wrapping_neg(), 0],
                [exp2(word(1)), 0],
                [step(2), 0],
            )
        };
        Self {
            error,
            weight,
            step: steps,
            feedback: flags & flag::IIR != 0,
        }
    }

    /// Shapes `exact`, the samples with their corrections, interleaved `width` to a frame,
    /// against `lossy`, the samples without: each loses the weight times its channel's last
    /// error, which is its correction or, under a negative weight with feedback, what was left
    /// of it.
    pub(crate) fn apply(&mut self, exact: &mut [i32], lossy: &[i32], width: usize) {
        for (i, (x, &y)) in exact.iter_mut().zip(lossy).enumerate() {
            let c = i % width.max(1);
            let (Some(error), Some(weight), Some(&step)) = (
                self.error.get_mut(c),
                self.weight.get_mut(c),
                self.step.get(c),
            ) else {
                continue;
            };
            *weight = weight.wrapping_add(step);
            let w = i64::from(*weight >> 16);
            let mut shaped = ((i64::from(*error) * w + 511) >> 10) as i32;
            let feedback = self.feedback && *weight < 0;
            if feedback && *error != 0 && shaped.unsigned_abs() >= error.unsigned_abs() {
                // The term never reaches the error's size: one less, by its own sign.
                let less = error.unsigned_abs().wrapping_sub(1) as i32;
                shaped = if shaped < 0 {
                    less.wrapping_neg()
                } else {
                    less
                };
            }
            let correction = x.wrapping_sub(y);
            *x = x.wrapping_sub(shaped);
            *error = if feedback {
                correction.wrapping_sub(shaped)
            } else {
                correction
            };
        }
    }
}

/// A correction block's sub-blocks, read from `body`.
pub(crate) fn correction(body: &[u8], crc: u32) -> Result<Correction<'_>, Error> {
    let mut found = Correction {
        crc,
        ..Correction::default()
    };
    for sub in crate::setup::sub_blocks(body) {
        match sub? {
            (0x7, data) => found.shaping = Some(data),
            (0xB, data) => found.bitstream = data,
            (0xC, data) => found.extra = Some(data),
            (0x2C, data) => found.windowed = Some(data),
            _ => {}
        }
    }
    Ok(found)
}

/// Reads the rest of a residual from the correction bitstream: its place within `low` to
/// `high`, as the lossless coder codes it.
#[inline]
pub(crate) fn rest(bits: &mut Bits<'_>, low: u64, high: u64) -> u64 {
    low + u64::from(crate::words::code(bits, high.wrapping_sub(low) as u32))
}

#[cfg(test)]
mod tests;
