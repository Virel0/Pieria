//! The arithmetic decoding engine's registers apart from the contexts (9.3.4.3), as plain
//! values a block's decoding copies out of [`super::Cabac`] and back: held in a local, they
//! stay in registers from bin to bin, where fields behind a reference would go to memory and
//! back each time.
//!
//! `ivlOffset` is kept at a fixed place, bit [`AT`] of `offset`, with the next `held` bits of
//! the slice data read ahead just below it. Comparing `offset` with `ivlCurrRange << AT`
//! compares the two registers; renormalising shifts both left, taking the bits read ahead into
//! `ivlOffset`; a word is read in below them when fewer than [`LEAST_HELD`] are left. It is
//! the engine of `pieria-h264`, whose H.264 version is the same but for where it starts.

use std::hint::select_unpredictable;

use super::Contexts;
use super::tables::{NEXT_LPS, RANGE_LPS};
#[cfg(test)]
use crate::craft::picker;

/// What a bin reads of the tables, in one place so that one address reaches both.
struct Tables {
    /// [`RANGE_LPS`] by `qRangeIdx`, then by a context's whole state, `pStateIdx << 1 | valMps`:
    /// bits 6 and 7 of `ivlCurrRange`, moved up by two, and the state make the place. A state
    /// is below 128; the places past it are there so that a state needs no bounds check.
    lps: [u8; 1024],
    /// A context's state after its most probable symbol and after its least, side by side, each
    /// with the bin that symbol is in the byte above it: picking one of the two picks the state
    /// to keep and the bin decoded together. The rows past 127 are there as `lps`'s are.
    next: [[u16; 2]; 256],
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
        let state = s >> 1;
        let mut q = 0;
        while q < 4 {
            lps[q << 8 | s] = RANGE_LPS[state][q];
            q += 1;
        }
        let mps = (s & 1) as u16;
        // transIdxMps: a state up, 62 and 63 staying.
        let up = if state >= 62 { state } else { state + 1 } as u16;
        let turned = if state == 0 { mps ^ 1 } else { mps };
        next[s] = [
            up << 1 | mps | mps << 8,
            (NEXT_LPS[state] as u16) << 1 | turned | (mps ^ 1) << 8,
        ];
        s += 1;
    }
    Tables { lps, next }
};

/// Where `ivlOffset` sits in `offset`: below it are at most `LEAST_HELD - 1 + WORD` bits read
/// ahead, and above it at most 10.
const AT: u32 = 40;

/// Bits read ahead at a time.
const WORD: u32 = 32;

/// The fewest bits held ahead between bins: a decision's renormalisation takes at most 7.
const LEAST_HELD: u32 = 8;

/// `ivlCurrRange`, and `ivlOffset` with the bits read ahead of it (see the module's notes).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Engine<'a> {
    data: &'a [u8],
    /// Where in `data` it started, and the next byte to read ahead.
    start: usize,
    pos: usize,
    range: u32,
    held: u32,
    /// `held` as the last bypass or terminating bin to take a bit left it, 0 once a word is
    /// read in after it.
    bypassed: u32,
    offset: u64,
}

impl<'a> Engine<'a> {
    /// An engine over `data`, to be started.
    pub(super) fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            start: 0,
            pos: 0,
            range: 510,
            held: LEAST_HELD,
            bypassed: 0,
            offset: 0,
        }
    }

    /// Initializes the engine at byte `at` of the data (9.3.2.6).
    pub(super) fn start(&mut self, at: usize) {
        self.start = at;
        self.pos = at;
        self.range = 510;
        // The first 9 bits are ivlOffset, the other 23 of the word read ahead.
        self.offset = u64::from(self.word()) << (AT + 9 - WORD);
        self.held = WORD - 9;
        self.bypassed = 0;
    }

    /// Whether it started on an `ivlOffset` below `ivlCurrRange`, asked before the first bin.
    /// H.265 forbids the two others there are, 510 and 511 (9.3.2.6).
    pub(super) fn started(&self) -> bool {
        self.offset < u64::from(self.range) << AT
    }

    /// The next four bytes of the data, zeros past its end.
    #[inline(always)]
    fn word(&mut self) -> u32 {
        let word = self
            .data
            .get(self.pos..)
            .and_then(|d| d.first_chunk::<4>())
            .map_or_else(|| self.tail(), |b| u32::from_be_bytes(*b));
        self.pos += 4;
        word
    }

    /// The last bytes of the data as a word, zeros after them.
    #[cold]
    fn tail(&self) -> u32 {
        let mut b = [0; 4];
        let rest = self.data.get(self.pos..).unwrap_or_default();
        for (to, from) in b.iter_mut().zip(rest) {
            *to = *from;
        }
        u32::from_be_bytes(b)
    }

    /// Reads the next word in below the bits held.
    #[inline(always)]
    fn refill(&mut self) {
        let word = u64::from(self.word());
        self.offset |= word << (AT - WORD - self.held);
        self.held += WORD;
        self.bypassed = 0;
    }

    /// The data it reads.
    pub(super) fn data(&self) -> &'a [u8] {
        self.data
    }

    /// How many bits of the data the bit-serial engine of 9.3.4.3 has read.
    pub(super) fn bits_read(&self) -> usize {
        (self.pos * 8).saturating_sub(self.held as usize)
    }

    /// Whether it has read well past the end of the data: the words of four bytes taken since
    /// it started, two at least, reach more than 8 bytes past it. A word all of whose bits are
    /// read counts the next one as taken too, unless a bypass or terminating bin read its last
    /// bit. Where damaged data is given up hangs on this, and so do the samples shown for it.
    pub(super) fn overrun(&self) -> bool {
        let read = self.bits_read().saturating_sub(self.start * 8);
        let word = WORD as usize;
        let waits = read.is_multiple_of(word) && self.bypassed == self.held;
        let words = (read / word + usize::from(!waits)).max(2);
        self.start + words * 4 > self.data.len() + 8
    }

    /// Decodes a bin with context `at` of `contexts` (9.3.4.3.2), with no branch on the bin: the
    /// registers and state after either symbol are worked out and one kept by a select the
    /// compiler is told not to turn into a branch, as a stream's bins are hard to guess.
    #[inline(always)]
    pub(crate) fn decision(&mut self, contexts: &mut Contexts, at: usize) -> bool {
        #[cfg(test)]
        if let Some(bin) = picker::decision(contexts, at) {
            return bin;
        }
        let Some(state) = contexts.get_mut(at) else {
            return false;
        };
        let s = usize::from(*state);
        let place = ((self.range & 0xC0) as usize) << 2 | s;
        let lps = TABLES.lps.get(place).map_or(2, |&v| u32::from(v));
        let mps_range = self.range - lps;
        let scaled = u64::from(mps_range) << AT;
        // The subtraction's borrow says which symbol it is: one comparison for the three picks.
        let (rest, most) = self.offset.overflowing_sub(scaled);
        let [up, down] = TABLES.next.get(s).copied().unwrap_or([0; 2]);
        let offset = select_unpredictable(most, self.offset, rest);
        let range = select_unpredictable(most, mps_range, lps);
        let kept = select_unpredictable(most, up, down);
        *state = kept as u8;
        // Renormalise (9.3.4.3.3): the range is from 2 to 510, so the shift is 0 to 7.
        let shift = range.leading_zeros().wrapping_sub(23) & 7;
        self.range = range << shift;
        self.offset = offset << shift;
        self.held = self.held.wrapping_sub(shift);
        if self.held < LEAST_HELD {
            self.refill();
        }
        kept & 0x100 != 0
    }

    /// Decodes a bypass bin (9.3.4.3.4).
    #[inline(always)]
    pub(crate) fn bypass(&mut self) -> bool {
        #[cfg(test)]
        if let Some(bin) = picker::bypass() {
            return bin;
        }
        self.offset <<= 1;
        self.held -= 1;
        self.bypassed = self.held;
        let scaled = u64::from(self.range) << AT;
        let one = self.offset >= scaled;
        self.offset -= scaled & 0u64.wrapping_sub(u64::from(one));
        if self.held < LEAST_HELD {
            self.refill();
        }
        one
    }

    /// Decodes `n` bypass bins, at most 32, as a number, first bin highest.
    #[inline]
    pub(crate) fn bypass_bits(&mut self, n: u32) -> u32 {
        #[cfg(test)]
        if let Some(bits) = picker::bypass_bits(n) {
            return bits;
        }
        (0..n).fold(0, |v, _| v << 1 | u32::from(self.bypass()))
    }

    /// Decodes a bin before termination (9.3.4.3.5).
    pub(super) fn terminate(&mut self) -> bool {
        self.range -= 2;
        if self.offset >= u64::from(self.range) << AT {
            return true;
        }
        if self.range < 256 {
            self.range <<= 1;
            self.offset <<= 1;
            self.held -= 1;
            self.bypassed = self.held;
            if self.held < LEAST_HELD {
                self.refill();
            }
        }
        false
    }
}
