//! The coder in hybrid mode (`docs/observations/wavpack-hybrid.md`): the count of ones and the
//! ranges are the lossless coder's, but where a channel's error limit is above 0 the magnitude
//! is found by halving its range, a bit a step, until the range is no wider than the limit, and
//! is the range's middle; the correction bitstream then gives its place within that range.

use pieria_core::Error;

use super::{Bits, Words, ZERO_RUN_BELOW, code, number, range};
use crate::correction::rest;
use crate::hybrid::Hybrid;

/// A residual in hybrid mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Residual {
    /// The lossy residual.
    pub(crate) value: i32,
    /// What the correction bitstream adds to it, 0 without one.
    pub(crate) rest: i32,
    /// Whether it was a zero of a run.
    pub(crate) run: bool,
}

impl Words {
    /// Decodes `out.len()` lossy residuals, channels taking turns where `stereo`, each to within
    /// `hybrid`'s limits, and where `correction` is given, the rest of each into its slice.
    #[inline(never)]
    pub(crate) fn decode_hybrid(
        &mut self,
        bits: &mut Bits<'_>,
        out: &mut [i32],
        stereo: bool,
        hybrid: &mut Hybrid,
        correction: Option<(&mut Bits<'_>, &mut [i32])>,
    ) -> Result<(), Error> {
        match (correction, stereo) {
            (None, true) => self.lossy_pairs(bits, out, hybrid),
            (None, false) => {
                for slot in out.iter_mut() {
                    hybrid.next_sample();
                    let residual = self.hybrid_word(bits, 0, hybrid, None)?;
                    if residual.run {
                        hybrid.zero_run_sample();
                    }
                    *slot = residual.value;
                }
                Ok(())
            }
            (Some((rests, spare)), _) => self.corrected(bits, out, stereo, hybrid, rests, spare),
        }
    }

    /// [`Words::decode_hybrid`] for a stereo block without its correction, a frame at a
    /// time, so that each channel's state is at hand without looking it up.
    #[inline(always)]
    fn lossy_pairs(
        &mut self,
        bits: &mut Bits<'_>,
        out: &mut [i32],
        hybrid: &mut Hybrid,
    ) -> Result<(), Error> {
        let (pairs, _) = out.as_chunks_mut::<2>();
        for [a, b] in pairs.iter_mut() {
            hybrid.next_sample();
            let residual = self.hybrid_word(bits, 0, hybrid, None)?;
            if residual.run {
                hybrid.zero_run_sample();
            }
            *a = residual.value;
            *b = self.hybrid_word(bits, 1, hybrid, None)?.value;
        }
        Ok(())
    }

    /// [`Words::decode_hybrid`] with a correction bitstream, the rest of each residual into
    /// `spare`.
    #[inline(always)]
    fn corrected(
        &mut self,
        bits: &mut Bits<'_>,
        out: &mut [i32],
        stereo: bool,
        hybrid: &mut Hybrid,
        rests: &mut Bits<'_>,
        spare: &mut [i32],
    ) -> Result<(), Error> {
        for (i, slot) in out.iter_mut().enumerate() {
            let channel = usize::from(stereo && i % 2 == 1);
            if channel == 0 {
                hybrid.next_sample();
            }
            let residual = self.hybrid_word(bits, channel, hybrid, Some(&mut *rests))?;
            if residual.run && channel == 0 {
                hybrid.zero_run_sample();
            }
            *slot = residual.value;
            if let Some(r) = spare.get_mut(i) {
                *r = residual.rest;
            }
        }
        Ok(())
    }

    /// Whether the next residual is a zero of a run, reading the run's length where one starts.
    /// The lossless coder reads the same; [`Words::decode`] keeps its own copy, so that its loop
    /// stays as it was.
    #[inline(always)]
    fn zero_run(&mut self, bits: &mut Bits<'_>) -> Result<bool, Error> {
        let [first, second] = &self.medians;
        if first[0] < ZERO_RUN_BELOW
            && second[0] < ZERO_RUN_BELOW
            && !self.holding_zero
            && !self.holding_one
        {
            if self.zeros > 0 {
                self.zeros -= 1;
                if self.zeros > 0 {
                    return Ok(true);
                }
            } else {
                self.zeros = number(bits)?;
                if self.zeros > 0 {
                    self.medians = [[0; 3]; 2];
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// One residual of `channel`.
    #[inline(always)]
    fn hybrid_word(
        &mut self,
        bits: &mut Bits<'_>,
        channel: usize,
        hybrid: &mut Hybrid,
        correction: Option<&mut Bits<'_>>,
    ) -> Result<Residual, Error> {
        if self.zero_run(bits)? {
            hybrid.heard(channel, 0);
            return Ok(Residual {
                value: 0,
                rest: 0,
                run: true,
            });
        }
        let ones = self.ones(bits)?;
        let median = self.medians.get_mut(channel).ok_or(Error::Invalid {
            at: 0,
            what: "a WavPack channel past two",
        })?;
        let (low, high) = range(median, ones);
        let limit = hybrid.limit.get(channel).copied().unwrap_or(0);
        let (magnitude, more) = if limit == 0 {
            (low.wrapping_add(code(bits, high.wrapping_sub(low))), 0)
        } else {
            let (mut low, mut high) = (u64::from(low), u64::from(high));
            let mut mid = (low + high + 1) >> 1;
            while high > low + u64::from(limit) {
                if bits.bit() {
                    low = mid;
                } else {
                    high = mid - 1;
                }
                mid = (low + high + 1) >> 1;
            }
            let more = correction.map_or(0, |c| rest(c, low, high).wrapping_sub(mid) as i32);
            (mid as u32, more)
        };
        let negative = bits.bit();
        hybrid.heard(channel, magnitude);
        Ok(if negative {
            Residual {
                value: !magnitude as i32,
                rest: more.wrapping_neg(),
                run: false,
            }
        } else {
            Residual {
                value: magnitude as i32,
                rest: more,
                run: false,
            }
        })
    }
}
