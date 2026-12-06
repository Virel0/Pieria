//! ALAC's entropy coder (`docs/observations/alac-entropy.md`): each residual is an adaptive
//! Rice code whose parameter follows a running history of the values before it, and where the
//! history falls low, a run of zeros is coded as one count.

use pieria_core::Error;

use crate::bits::Bits;

/// The longest prefix of ones a value has; one this long is followed by the value whole.
pub(crate) const PREFIX_LIMIT: u32 = 9;
/// The history's fractional bits: it decays by `pb / 2^HISTORY_SHIFT` of itself a value, and
/// a parameter is chosen from it shifted down by as much.
pub(crate) const HISTORY_SHIFT: u32 = 9;
/// Added to the shifted history before the parameter is its base-2 logarithm.
pub(crate) const PARAMETER_BIAS: u32 = 3;
/// Values above this saturate the history at it.
pub(crate) const HISTORY_CEILING: u32 = 0xFFFF;
/// A history below this after a value means a run of zeros follows.
pub(crate) const ZERO_RUN_BELOW: u32 = 128;
/// A zero run's count is written whole in this many bits after a full prefix.
pub(crate) const ZERO_RUN_BITS: u32 = 16;

/// The coder's settings for one channel: the cookie's `pb` scaled by the channel's factor, and
/// its `mb` and `kb`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Coder {
    pub(crate) pb: u32,
    pub(crate) mb: u32,
    pub(crate) kb: u32,
}

/// Decodes `out.len()` residuals whose escaped values take `width` bits, at most 32. Residuals
/// wrap to 32 bits, as the predictor's arithmetic does.
pub(crate) fn residuals(
    bits: &mut Bits<'_>,
    out: &mut [i32],
    width: u32,
    coder: Coder,
) -> Result<(), Error> {
    if coder.kb == 0 {
        return Err(Error::Invalid {
            at: 0,
            what: "a compressed ALAC frame whose setup has no Rice parameter",
        });
    }
    let n = out.len();
    let mut history = coder.mb;
    let mut modifier = 0;
    let mut i = 0;
    while let Some(slot) = out.get_mut(i) {
        let k = log2((history >> HISTORY_SHIFT) + PARAMETER_BIAS).min(coder.kb);
        let v = value(bits, k, width).wrapping_add(modifier);
        modifier = 0;
        *slot = unfold(v);
        i += 1;
        history = if v > HISTORY_CEILING {
            HISTORY_CEILING
        } else {
            history
                .wrapping_add(v.wrapping_mul(coder.pb))
                .wrapping_sub(history.wrapping_mul(coder.pb) >> HISTORY_SHIFT)
        };
        if history < ZERO_RUN_BELOW && i < n {
            // From 2 to 8 for a history below 128.
            let k = (history.leading_zeros() + ((history + 16) >> 6)).saturating_sub(24);
            let zeros = value(bits, k, ZERO_RUN_BITS);
            let run = out.get_mut(i..i + zeros as usize).ok_or(Error::Invalid {
                at: 0,
                what: "an ALAC zero run past the end of its frame",
            })?;
            run.fill(0);
            i += zeros as usize;
            // The value after a run is coded one less, as it can't be a zero. A run can't
            // reach 65,535 in the frames Pieria takes (`Config::parse`), so whether a run that
            // long changes this wasn't observed.
            modifier = 1;
            history = 0;
        }
    }
    Ok(())
}

/// The base-2 logarithm of `x`, at least 1, rounded down.
#[inline(always)]
pub(crate) fn log2(x: u32) -> u32 {
    31 - x.leading_zeros()
}

/// The signed residual a coded value stands for: even values are positive, odd ones negative.
#[inline(always)]
fn unfold(v: u32) -> i32 {
    let magnitude = (u64::from(v) + 1) >> 1;
    let r = magnitude as u32 as i32;
    if v & 1 == 1 { r.wrapping_neg() } else { r }
}

/// One value with Rice parameter `k`, from 1 to 23: a prefix of ones, then `k` bits of
/// remainder, or `k - 1` where the remainder is 0; or, after a prefix of [`PREFIX_LIMIT`] ones,
/// the value whole in `width` bits. The history keeps `k` within 23 (a 32-bit history shifted
/// by [`HISTORY_SHIFT`]), so a prefix, its end and the remainder come from one 32-bit peek.
#[inline(always)]
fn value(bits: &mut Bits<'_>, k: u32, width: u32) -> u32 {
    let word = bits.peek32();
    let prefix = (!word).leading_zeros().min(PREFIX_LIMIT);
    if prefix == PREFIX_LIMIT {
        bits.skip(PREFIX_LIMIT);
        return bits.read(width);
    }
    let k = k.clamp(1, 23);
    let m = (1u32 << k) - 1;
    let rest = (word << (prefix + 1)) >> (32 - k);
    let base = prefix * m;
    if rest < 2 {
        bits.skip(prefix + k);
        base
    } else {
        bits.skip(prefix + 1 + k);
        base + rest - 1
    }
}

#[cfg(test)]
mod tests;
