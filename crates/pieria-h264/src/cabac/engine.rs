//! The arithmetic decoding engine's registers apart from the contexts (9.3.3.2), as plain
//! values a block's decoding copies out of [`super::Cabac`] and back: held in a local, they
//! stay in registers from bin to bin, where fields behind a reference would go to memory and
//! back each time.
//!
//! `codIOffset` is kept at a fixed place, bit [`AT`] of `offset`, with the next `held` bits of
//! the slice data read ahead just below it. Comparing `offset` with `codIRange << AT` compares
//! the two registers, a shift the processor does for free in the comparison; renormalising
//! shifts both registers left, taking the bits read ahead into `codIOffset`; a word is read in
//! below them when fewer than [`LEAST_HELD`] are left.

use super::{NEXT_LPS, NEXT_MPS, RANGE_LPS};
use crate::bits::Bits;
use crate::error::Corrupt;

/// Where `codIOffset` sits in `offset`: below it are at most `LEAST_HELD - 1 + WORD` bits read
/// ahead, and above it at most 9.
pub(super) const AT: u32 = 40;

/// Bits read ahead at a time.
const WORD: u32 = 32;

/// The fewest bits held ahead between bins: a decision's renormalisation takes at most 7.
const LEAST_HELD: u32 = 8;

/// `codIRange`, and `codIOffset` with the bits read ahead of it (see the module's notes).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Engine<'a> {
    pub(super) bits: Bits<'a>,
    pub(super) range: u32,
    pub(super) offset: u64,
    pub(super) held: u32,
}

impl Engine<'_> {
    /// Reads the next word of the slice data in below the bits held.
    #[inline(always)]
    pub(super) fn refill(&mut self) {
        let word = u64::from(self.bits.read(WORD));
        self.offset |= word << (AT - WORD - self.held);
        self.held += WORD;
    }

    /// Renormalises (9.3.3.2.2): doubles `codIRange` until it is at least 256, taking as many
    /// bits into `codIOffset`. `codIRange` is from 2 to 510, so the shift is 0 to 7.
    #[inline(always)]
    pub(super) fn renorm(&mut self) {
        let shift = self.range.leading_zeros().wrapping_sub(23) & 7;
        self.range <<= shift;
        self.offset <<= shift;
        self.held = self.held.wrapping_sub(shift);
        if self.held < LEAST_HELD {
            self.refill();
        }
    }

    /// Decodes a bin with the context whose state is `state` (9.3.3.2.1), with no branch on
    /// the bin: the registers and state after either symbol are worked out and one kept by a
    /// mask, as a stream's bins are hard to guess and the compiler would otherwise branch.
    #[inline(always)]
    pub(crate) fn decision(&mut self, state: &mut u8) -> u8 {
        let s = usize::from(*state) & 127;
        let q = ((self.range >> 6) & 3) as usize;
        let lps = RANGE_LPS
            .get(s >> 1)
            .and_then(|row| row.get(q))
            .map_or(2, |&v| u32::from(v));
        let mps_range = self.range - lps;
        let scaled = u64::from(mps_range) << AT;
        let least = self.offset >= scaled;
        // All ones after the least probable symbol, else zeros.
        let mask = 0u64.wrapping_sub(u64::from(least));
        self.offset -= scaled & mask;
        let mask32 = mask as u32;
        self.range = (lps & mask32) | (mps_range & !mask32);
        let up = NEXT_MPS.get(s).copied().unwrap_or(0);
        let down = NEXT_LPS.get(s).copied().unwrap_or(0);
        *state = up ^ ((up ^ down) & mask as u8);
        self.renorm();
        (s as u8 & 1) ^ u8::from(least)
    }

    /// Decodes a bin in bypass mode (9.3.3.2.3).
    #[inline(always)]
    pub(crate) fn bypass(&mut self) -> u8 {
        self.offset <<= 1;
        self.held -= 1;
        let scaled = u64::from(self.range) << AT;
        let one = self.offset >= scaled;
        self.offset -= scaled & 0u64.wrapping_sub(u64::from(one));
        if self.held < LEAST_HELD {
            self.refill();
        }
        u8::from(one)
    }

    /// A `k`-th order Exp-Golomb value in bypass bins (9.3.2.3).
    pub(crate) fn exp_golomb(&mut self, mut k: u32) -> Result<u32, Corrupt> {
        let mut v = 0u32;
        while self.bypass() == 1 {
            v = v.checked_add(1 << k).ok_or(Corrupt)?;
            k += 1;
            if k > 24 {
                return Err(Corrupt);
            }
        }
        while k > 0 {
            k -= 1;
            v += u32::from(self.bypass()) << k;
        }
        Ok(v)
    }
}
