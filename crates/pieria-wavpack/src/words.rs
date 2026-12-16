//! WavPack's entropy coder (`docs/observations/wavpack-entropy.md`): each residual's magnitude
//! falls in one of a run of ranges set by three running medians per channel, a count of ones
//! choosing the range and a code within it giving the value, the counts' parity telling ahead
//! whether the next count is zero; where both channels' first median falls below 2, a count of
//! zeros is coded once instead. Arithmetic is 32-bit and wraps, as ffmpeg's decoder's does.

use pieria_core::Error;

use crate::bits::Bits;

/// A count of exactly this many ones is followed by a number to add to it.
const ESCAPE: u32 = 16;
/// The most ones a count reads; it stops there without a zero.
const MOST_ONES: u32 = 33;
/// A number this many bits long or more makes ffmpeg's decoder give its block as silence.
const LONGEST_NUMBER: u32 = 32;
/// Below this, both channels' first median start a run of zeros.
const ZERO_RUN_BELOW: u32 = 2;
/// The medians' rates: each steps by its value over these, rounded up.
const DIV: [u32; 3] = [128, 64, 32];
/// How far a median moves up after a value above it, and down after one below, in steps.
const UP: u32 = 5;
const DOWN: u32 = 2;

/// The coder's state through a block.
#[derive(Debug, Clone)]
pub(crate) struct Words {
    medians: [[u32; 3]; 2],
    holding_one: bool,
    holding_zero: bool,
    zeros: u32,
}

impl Words {
    /// The coder for a block whose entropy sub-block gave `medians`.
    pub(crate) fn new(medians: [[u32; 3]; 2]) -> Self {
        Self {
            medians,
            holding_one: false,
            holding_zero: false,
            zeros: 0,
        }
    }

    /// Decodes `out.len()` residuals, channels taking turns where `stereo`.
    pub(crate) fn decode(
        &mut self,
        bits: &mut Bits<'_>,
        out: &mut [i32],
        stereo: bool,
    ) -> Result<(), Error> {
        if stereo {
            // A frame at a time, so that each channel's medians are at hand without looking
            // them up.
            let (pairs, _) = out.as_chunks_mut::<2>();
            for [a, b] in pairs.iter_mut() {
                *a = self.word(bits, 0)?;
                *b = self.word(bits, 1)?;
            }
        } else {
            for slot in out.iter_mut() {
                *slot = self.word(bits, 0)?;
            }
        }
        Ok(())
    }

    /// One residual of `channel`.
    #[inline(always)]
    fn word(&mut self, bits: &mut Bits<'_>, channel: usize) -> Result<i32, Error> {
        self.word_from(bits, channel, true)
    }

    /// [`Words::word`], from the bits at hand at once where `at_once` and they hold the
    /// residual, and otherwise a part at a time, as the slower way reads every residual.
    #[inline(always)]
    fn word_from(
        &mut self,
        bits: &mut Bits<'_>,
        channel: usize,
        at_once: bool,
    ) -> Result<i32, Error> {
        let [first, second] = &self.medians;
        if first[0] < ZERO_RUN_BELOW
            && second[0] < ZERO_RUN_BELOW
            && !self.holding_zero
            && !self.holding_one
        {
            if self.zeros > 0 {
                self.zeros -= 1;
                if self.zeros > 0 {
                    return Ok(0);
                }
            } else {
                self.zeros = number(bits)?;
                if self.zeros > 0 {
                    self.medians = [[0; 3]; 2];
                    return Ok(0);
                }
            }
        }
        if at_once
            && bits.fill()
            && let Some(value) = self.at_hand(bits, channel)
        {
            return Ok(value);
        }
        let ones = self.ones(bits)?;
        let median = self
            .medians
            .get_mut(channel)
            .ok_or(invalid("a WavPack channel past two"))?;
        let (low, high) = range(median, ones);
        let low = low.wrapping_add(code(bits, high.wrapping_sub(low)));
        Ok(if bits.bit() { !low as i32 } else { low as i32 })
    }

    /// [`Words::word`] past the run of zeros, from the 56 bits or more at hand, which hold
    /// any residual whose count of ones is below [`ESCAPE`]: its count, at most 16 bits, its
    /// code, at most 32, and its sign. `None`, with nothing read or changed, for a longer
    /// count.
    #[inline(always)]
    fn at_hand(&mut self, bits: &mut Bits<'_>, channel: usize) -> Option<i32> {
        let word = bits.peek64();
        let (count, mut used) = if self.holding_zero {
            (0, 0)
        } else {
            let count = word.trailing_ones();
            if count >= ESCAPE {
                return None;
            }
            (count, count + 1)
        };
        let median = self.medians.get_mut(channel)?;
        // As [`Words::ones`] holds the parity over.
        let ones = if self.holding_zero {
            self.holding_zero = false;
            0
        } else {
            let odd = count & 1 == 1;
            let ones = (count >> 1) + u32::from(self.holding_one);
            self.holding_one = odd;
            self.holding_zero = !odd;
            ones
        };
        let (low, high) = range(median, ones);
        let most = high.wrapping_sub(low);
        // As [`code`] reads it.
        let rest = word >> used;
        let code = if most < 2 {
            used += most;
            (rest as u32) & most
        } else {
            let width = 32 - most.leading_zeros();
            let extras = ((1u64 << width) - u64::from(most) - 1) as u32;
            let code = (rest as u32) & (u32::MAX >> (33 - width));
            used += width - 1;
            if code >= extras {
                used += 1;
                (code << 1)
                    .wrapping_sub(extras)
                    .wrapping_add(((rest >> (width - 1)) & 1) as u32)
            } else {
                code
            }
        };
        let value = low.wrapping_add(code);
        let negative = (word >> used) & 1 == 1;
        bits.consume(used + 1);
        Some(if negative {
            !value as i32
        } else {
            value as i32
        })
    }

    /// The count of ones choosing the next value's range, with the parity held over.
    #[inline(always)]
    fn ones(&mut self, bits: &mut Bits<'_>) -> Result<u32, Error> {
        if self.holding_zero {
            self.holding_zero = false;
            return Ok(0);
        }
        let mut ones = count_ones(bits);
        if ones == ESCAPE {
            ones = number(bits)?.wrapping_add(ESCAPE);
        }
        let odd = ones & 1 == 1;
        ones = if self.holding_one {
            (ones >> 1) + 1
        } else {
            ones >> 1
        };
        self.holding_one = odd;
        self.holding_zero = !odd;
        Ok(ones)
    }
}

/// The range of magnitudes a count of `ones` selects, moving the medians as it goes.
#[inline(always)]
fn range(median: &mut [u32; 3], ones: u32) -> (u32, u32) {
    let [m0, m1, m2] = median;
    if ones == 0 {
        let high = step(*m0).wrapping_sub(1);
        down(m0, DIV[0]);
        return (0, high);
    }
    let mut low = step(*m0);
    up(m0, DIV[0]);
    if ones == 1 {
        let high = low.wrapping_add(step(*m1)).wrapping_sub(1);
        down(m1, DIV[1]);
        return (low, high);
    }
    low = low.wrapping_add(step(*m1));
    up(m1, DIV[1]);
    if ones == 2 {
        let high = low.wrapping_add(step(*m2)).wrapping_sub(1);
        down(m2, DIV[2]);
        return (low, high);
    }
    low = low.wrapping_add((ones - 2).wrapping_mul(step(*m2)));
    let high = low.wrapping_add(step(*m2)).wrapping_sub(1);
    up(m2, DIV[2]);
    (low, high)
}

/// A median's step: a sixteenth of it, plus one.
#[inline(always)]
fn step(m: u32) -> u32 {
    (m >> 4) + 1
}

#[inline(always)]
fn up(m: &mut u32, div: u32) {
    *m = m.wrapping_add((m.wrapping_add(div) / div).wrapping_mul(UP));
}

#[inline(always)]
fn down(m: &mut u32, div: u32) {
    *m = m.wrapping_sub((m.wrapping_add(div - 2) / div).wrapping_mul(DOWN));
}

/// Ones up to a zero, which is read too, or up to [`MOST_ONES`].
#[inline(always)]
fn count_ones(bits: &mut Bits<'_>) -> u32 {
    let run = bits.ones(32);
    if run < 32 {
        return run;
    }
    // After 32 ones, a 33rd ends the count, and so does a zero.
    if bits.bit() { MOST_ONES } else { 32 }
}

/// A number coded as a run of ones (its length in bits), a zero, then its bits below the top
/// one, lowest first; a run of 0 or 1 is the number itself.
fn number(bits: &mut Bits<'_>) -> Result<u32, Error> {
    let length = bits.ones(LONGEST_NUMBER);
    if length >= LONGEST_NUMBER {
        return Err(invalid("a WavPack number of 32 bits or more"));
    }
    if length < 2 {
        return Ok(length);
    }
    let rest = bits.read(length - 1);
    Ok(rest | 1u32 << (length - 1))
}

/// A code from 0 to `most`: one bit fewer than `most` takes where the code is small enough, and
/// one more bit where it isn't.
#[inline(always)]
pub(crate) fn code(bits: &mut Bits<'_>, most: u32) -> u32 {
    if most < 2 {
        return if most == 1 { u32::from(bits.bit()) } else { 0 };
    }
    let width = 32 - most.leading_zeros();
    let extras = ((1u64 << width) - u64::from(most) - 1) as u32;
    let code = bits.read(width - 1);
    if code >= extras {
        (code << 1)
            .wrapping_sub(extras)
            .wrapping_add(u32::from(bits.bit()))
    } else {
        code
    }
}

fn invalid(what: &'static str) -> Error {
    Error::Invalid { at: 0, what }
}

mod hybrid;
#[cfg(test)]
mod tests;
