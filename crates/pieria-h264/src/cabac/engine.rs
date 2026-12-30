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

use std::hint::select_unpredictable;

use super::{NEXT_LPS, NEXT_MPS, RANGE_LPS};
use crate::bits::Bits;
use crate::error::Corrupt;

/// What a bin reads of the tables, in one place so that one address reaches both.
struct Tables {
    /// [`RANGE_LPS`] by `qCodIRangeIdx`, then by a context's whole state, `pStateIdx << 1 |
    /// valMPS`: bits 6 and 7 of `codIRange`, moved up by two, and the state make the place, with
    /// no shift of the range down first. A state is below 128; the places past it are there so
    /// that a state as a byte needs no bounds check.
    lps: [u8; 1024],
    /// A context's state after its most probable symbol and after its least ([`NEXT_MPS`] and
    /// [`NEXT_LPS`]), side by side, each with the bin that symbol is in the byte above it:
    /// picking one of the two picks the state to keep and the bin decoded together. The rows
    /// past 127 are there as `lps`'s are.
    next: [[u16; 2]; 256],
    /// How far up a `codIRange` moves to be 256 or more ([`shift_of`]).
    #[cfg(target_arch = "x86_64")]
    shift: [u8; 512],
}

/// The tables.
#[allow(
    clippy::indexing_slicing,
    reason = "worked out at compile time, where an index past a table stops the build"
)]
static TABLES: Tables = {
    let mut lps = [2; 1024];
    let mut next = [[0; 2]; 256];
    let mut s = 0;
    while s < 128 {
        let mut q = 0;
        while q < 4 {
            lps[q << 8 | s] = RANGE_LPS[s >> 1][q];
            q += 1;
        }
        let mps = (s & 1) as u16;
        next[s] = [
            NEXT_MPS[s] as u16 | mps << 8,
            NEXT_LPS[s] as u16 | (mps ^ 1) << 8,
        ];
        s += 1;
    }
    #[cfg(target_arch = "x86_64")]
    let shift = {
        let mut shift = [0; 512];
        let mut range = 0;
        while range < 512 {
            shift[range] = shift_worked_out(range as u32) as u8;
            range += 1;
        }
        shift
    };
    Tables {
        lps,
        next,
        #[cfg(target_arch = "x86_64")]
        shift,
    }
};

/// The shift that takes `range`, from 2 to 510, to 256 or more: 0 to 7.
#[inline(always)]
const fn shift_worked_out(range: u32) -> u32 {
    range.leading_zeros().wrapping_sub(23) & 7
}

/// [`shift_worked_out`] from a table where counting zeros takes three instructions more, as on
/// x86-64 without an instruction for it, and every bin waits for the shift of the one before.
#[inline(always)]
fn shift_of(range: u32) -> u32 {
    #[cfg(target_arch = "x86_64")]
    return TABLES
        .shift
        .get(range as usize & 511)
        .map_or(0, |&s| u32::from(s));
    #[cfg(not(target_arch = "x86_64"))]
    shift_worked_out(range)
}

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
        let shift = shift_of(self.range);
        self.range <<= shift;
        self.offset <<= shift;
        self.held = self.held.wrapping_sub(shift);
        if self.held < LEAST_HELD {
            self.refill();
        }
    }

    /// Decodes a bin with the context whose state is `state` (9.3.3.2.1), with no branch on
    /// the bin: the registers and state after either symbol are worked out and one kept by a
    /// select the compiler is told not to turn into a branch, as a stream's bins are hard to
    /// guess.
    #[inline(always)]
    pub(crate) fn decision(&mut self, state: &mut u8) -> u8 {
        let s = usize::from(*state);
        let place = ((self.range & 0xC0) as usize) << 2 | s;
        let lps = TABLES.lps.get(place).map_or(2, |&v| u32::from(v));
        let mps_range = self.range - lps;
        let scaled = u64::from(mps_range) << AT;
        // The subtraction's borrow says which symbol it is: one comparison for the three picks.
        let (rest, most) = self.offset.overflowing_sub(scaled);
        // Both next states side by side, which one load can fetch before the comparison and a
        // select pick after it; with a table for each, the compiler loaded from the table picked
        // after it, a load the next bin waits for when it has the same context.
        let [up, down] = TABLES.next.get(s).copied().unwrap_or([0; 2]);
        self.offset = select_unpredictable(most, self.offset, rest);
        self.range = select_unpredictable(most, mps_range, lps);
        let kept = select_unpredictable(most, up, down);
        *state = kept as u8;
        self.renorm();
        u8::from(kept & 0x100 != 0)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_range_moves_up_to_256_or_more() {
        for range in 2..=510u32 {
            let want = (0..8).find(|s| range << s >= 256);
            assert_eq!(Some(shift_of(range)), want, "{range}");
            assert_eq!(Some(shift_worked_out(range)), want, "{range}");
        }
    }
}
