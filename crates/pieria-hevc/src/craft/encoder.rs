//! The arithmetic encoder (ITU-T H.265, 9.3.5), to code the crafted streams' slice data and to
//! check the decoder's engine against.

use super::Writer;
use crate::cabac::tables::{NEXT_LPS, RANGE_LPS};
use crate::cabac::{CONTEXTS, Contexts};

/// The encoder: `ivlLow`, `ivlCurrRange`, the bits held back until a carry is known, and the
/// context variables.
#[derive(Debug, Clone)]
pub(crate) struct Encoder {
    low: u32,
    range: u32,
    first: bool,
    outstanding: u32,
    pub(crate) contexts: Contexts,
    pub(crate) out: Writer,
}

impl Encoder {
    /// An encoder writing after what `out` holds, which ends on a whole byte.
    pub(crate) fn new(out: Writer, contexts: Contexts) -> Self {
        assert!(out.aligned());
        Self {
            low: 0,
            range: 510,
            first: true,
            outstanding: 0,
            contexts,
            out,
        }
    }

    /// Starts the engine again (9.3.2.6), keeping the contexts: after PCM samples, and where
    /// a substream starts.
    pub(crate) fn restart(&mut self) {
        assert!(self.out.aligned());
        (self.low, self.range, self.first, self.outstanding) = (0, 510, true, 0);
    }

    fn put_bit(&mut self, bit: u32) {
        if self.first {
            self.first = false;
        } else {
            self.out.put(u64::from(bit), 1);
        }
        while self.outstanding > 0 {
            self.out.put(u64::from(1 - bit), 1);
            self.outstanding -= 1;
        }
    }

    fn renormalize(&mut self) {
        while self.range < 256 {
            if self.low < 256 {
                self.put_bit(0);
            } else if self.low >= 512 {
                self.low -= 512;
                self.put_bit(1);
            } else {
                self.low -= 256;
                self.outstanding += 1;
            }
            self.range <<= 1;
            self.low <<= 1;
        }
    }

    /// Codes `bin` with context `at`.
    pub(crate) fn decision(&mut self, at: usize, bin: bool) {
        assert!(at < CONTEXTS);
        let state = self.contexts[at];
        let (s, mps) = (usize::from(state >> 1), state & 1);
        let lps = u32::from(RANGE_LPS[s][(self.range >> 6 & 3) as usize]);
        self.range -= lps;
        self.contexts[at] = if u8::from(bin) != mps {
            self.low += self.range;
            self.range = lps;
            NEXT_LPS[s] << 1 | if s == 0 { 1 - mps } else { mps }
        } else {
            (if s < 62 { s as u8 + 1 } else { s as u8 }) << 1 | mps
        };
        self.renormalize();
    }

    /// Codes a bypass bin.
    pub(crate) fn bypass(&mut self, bin: bool) {
        self.low <<= 1;
        if bin {
            self.low += self.range;
        }
        if self.low >= 1024 {
            self.put_bit(1);
            self.low -= 1024;
        } else if self.low < 512 {
            self.put_bit(0);
        } else {
            self.low -= 512;
            self.outstanding += 1;
        }
    }

    /// Codes the low `n` bits of `value` as bypass bins, highest first.
    pub(crate) fn bypass_bits(&mut self, value: u64, n: u32) {
        for i in (0..n).rev() {
            self.bypass(value >> i & 1 != 0);
        }
    }

    /// Codes a bin before termination. After a 1 the engine is flushed, its last bit a one, and
    /// the output is filled with zero bits to a whole byte.
    pub(crate) fn terminate(&mut self, bin: bool) {
        self.range -= 2;
        if !bin {
            self.renormalize();
            return;
        }
        self.low += self.range;
        self.range = 2;
        self.renormalize();
        self.put_bit(self.low >> 9 & 1);
        self.out.put(u64::from((self.low >> 7 & 3) | 1), 2);
        self.out.align();
    }
}
