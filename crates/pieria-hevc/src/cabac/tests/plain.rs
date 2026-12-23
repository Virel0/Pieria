//! The engine written plainly: `ivlOffset` with every bit read ahead of it in one number, a
//! branch on each symbol. [`super::Cabac`] gives its bins, and stops where it stops.

use crate::cabac::Contexts;
use crate::cabac::tables::{NEXT_LPS, RANGE_LPS};

pub(super) struct Plain<'a> {
    data: &'a [u8],
    /// Next byte to read in.
    pos: usize,
    range: u32,
    window: u64,
    /// How many bits of `window` are below `ivlOffset`.
    held: u32,
    pub(super) contexts: Contexts,
}

impl<'a> Plain<'a> {
    pub(super) fn new(data: &'a [u8], at: usize, contexts: Contexts) -> Self {
        let mut c = Self {
            data,
            pos: at,
            range: 510,
            window: 0,
            held: 0,
            contexts,
        };
        c.refill();
        c.refill();
        // ivlOffset is the first 9 bits.
        c.held -= 9;
        c
    }

    /// Reads four more bytes in below the bits held, zeros past the end of the data.
    fn refill(&mut self) {
        let word = self
            .data
            .get(self.pos..)
            .and_then(|d| d.first_chunk::<4>())
            .map_or_else(|| self.tail(), |b| u32::from_be_bytes(*b));
        self.pos += 4;
        self.window = self.window << 32 | u64::from(word);
        self.held += 32;
    }

    /// The last bytes of the data as a word, zeros after them.
    fn tail(&self) -> u32 {
        let mut b = [0; 4];
        let rest = self.data.get(self.pos..).unwrap_or_default();
        for (to, from) in b.iter_mut().zip(rest) {
            *to = *from;
        }
        u32::from_be_bytes(b)
    }

    /// Whether the engine has read well past the end of its data, as only damaged data makes it.
    pub(super) fn overrun(&self) -> bool {
        self.pos > self.data.len() + 8
    }

    /// The byte of the data after the last bit the bit-serial engine of 9.3.4.3 has read: where
    /// PCM samples or the next substream start after a terminating bin.
    pub(super) fn next_byte(&self) -> usize {
        let bits = (self.pos * 8).saturating_sub(self.held as usize);
        bits.div_ceil(8)
    }

    /// Decodes a bin with context `at` (9.3.4.3.2).
    pub(super) fn decision(&mut self, at: usize) -> bool {
        let Some(state) = self.contexts.get_mut(at) else {
            return false;
        };
        let s = usize::from(*state >> 1);
        let mps = *state & 1;
        let q = (self.range >> 6 & 3) as usize;
        let lps = RANGE_LPS
            .get(s)
            .and_then(|r| r.get(q))
            .map_or(2, |&v| u32::from(v));
        self.range -= lps;
        let scaled = u64::from(self.range) << self.held;
        let bin;
        if self.window < scaled {
            bin = mps;
            *state = ((s as u8 + 1).min(62).max(s as u8 & 63) << 1) | mps;
            if self.range >= 256 {
                return bin != 0;
            }
        } else {
            self.window -= scaled;
            self.range = lps;
            bin = mps ^ 1;
            let next = NEXT_LPS.get(s).copied().unwrap_or(0);
            *state = next << 1 | if s == 0 { mps ^ 1 } else { mps };
        }
        let shift = self.range.leading_zeros().saturating_sub(23);
        self.range <<= shift;
        if self.held < shift + 1 {
            self.refill();
        }
        self.held -= shift;
        bin != 0
    }

    /// Decodes a bypass bin (9.3.4.3.4).
    pub(super) fn bypass(&mut self) -> bool {
        if self.held == 0 {
            self.refill();
        }
        self.held -= 1;
        let scaled = u64::from(self.range) << self.held;
        if self.window >= scaled {
            self.window -= scaled;
            true
        } else {
            false
        }
    }

    /// Decodes a bin before termination (9.3.4.3.5).
    pub(super) fn terminate(&mut self) -> bool {
        self.range -= 2;
        let scaled = u64::from(self.range) << self.held;
        if self.window >= scaled {
            return true;
        }
        if self.range < 256 {
            self.range <<= 1;
            if self.held == 0 {
                self.refill();
            }
            self.held -= 1;
        }
        false
    }
}
