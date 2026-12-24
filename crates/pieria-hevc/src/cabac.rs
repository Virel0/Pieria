//! CABAC parsing (ITU-T H.265, 9.3): the arithmetic decoding engine, with the context
//! variables a slice segment's syntax elements adapt.
//!
//! The engine keeps `ivlOffset` at the top of a 64-bit window with the bits read ahead below
//! it, so a bin compares and shifts registers and reads the slice data a word at a time.
//! Reading past the end of the data gives zero bits and is counted, so damaged data ends its
//! slice segment at the next coding tree unit instead of running on.
//!
//! In tests a picker may answer in the engine's place (`craft/picker.rs`), so the parser writes
//! streams instead of reading them.

#[cfg(test)]
use crate::craft::picker;
use crate::error::Corrupt;

mod init;
pub(crate) mod tables;

pub(crate) use init::{CONTEXTS, ctx, initial};
use tables::{NEXT_LPS, RANGE_LPS};

/// The context variables: each `pStateIdx << 1 | valMps`.
pub(crate) type Contexts = [u8; CONTEXTS];

/// The arithmetic decoder over one substream of a slice segment's data.
#[derive(Debug, Clone)]
pub(crate) struct Cabac<'a> {
    data: &'a [u8],
    /// The next byte of `data` to read into the window.
    pos: usize,
    /// `ivlCurrRange`.
    range: u32,
    /// `ivlOffset` above `held` bits read ahead.
    window: u64,
    held: u32,
    /// The context variables.
    pub(crate) contexts: Contexts,
}

impl<'a> Cabac<'a> {
    /// An engine over `data` with `contexts`, initialized as 9.3.2.6 says.
    pub(crate) fn new(data: &'a [u8], contexts: Contexts) -> Self {
        let mut c = Self {
            data,
            pos: 0,
            range: 510,
            window: 0,
            held: 0,
            contexts,
        };
        c.start(0);
        c
    }

    /// Initializes the engine at byte `at` of the data (9.3.2.6): after PCM samples, or where a
    /// substream starts.
    pub(crate) fn start(&mut self, at: usize) {
        #[cfg(test)]
        if picker::start(at) {
            return;
        }
        self.pos = at;
        self.range = 510;
        self.window = 0;
        self.held = 0;
        self.refill();
        self.refill();
        // ivlOffset is the first 9 bits.
        self.held = self.held.saturating_sub(9);
    }

    /// Reads four more bytes in below the bits held, zeros past the end of the data.
    #[inline]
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
    #[cold]
    fn tail(&self) -> u32 {
        let mut b = [0; 4];
        let rest = self.data.get(self.pos..).unwrap_or_default();
        for (to, from) in b.iter_mut().zip(rest) {
            *to = *from;
        }
        u32::from_be_bytes(b)
    }

    /// Whether the engine has read well past the end of its data, as only damaged data makes it.
    pub(crate) fn overrun(&self) -> bool {
        self.pos > self.data.len() + 8
    }

    /// The byte of the data after the last bit the bit-serial engine of 9.3.4.3 has read: where
    /// PCM samples or the next substream start after a terminating bin.
    pub(crate) fn next_byte(&self) -> usize {
        #[cfg(test)]
        if picker::picking() {
            return 0;
        }
        let bits = (self.pos * 8).saturating_sub(self.held as usize);
        bits.div_ceil(8)
    }

    /// Decodes a bin with context `at` (9.3.4.3.2).
    #[inline]
    pub(crate) fn decision(&mut self, at: usize) -> bool {
        #[cfg(test)]
        if let Some(bin) = picker::decision(&mut self.contexts, at) {
            return bin;
        }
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
    #[inline]
    pub(crate) fn bypass(&mut self) -> bool {
        #[cfg(test)]
        if let Some(bin) = picker::bypass() {
            return bin;
        }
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

    /// Decodes `n` bypass bins, at most 32, as a number, first bin highest.
    #[inline]
    pub(crate) fn bypass_bits(&mut self, n: u32) -> u32 {
        #[cfg(test)]
        if let Some(bits) = picker::bypass_bits(n) {
            return bits;
        }
        (0..n).fold(0, |v, _| v << 1 | u32::from(self.bypass()))
    }

    /// Decodes a bin before termination (9.3.4.3.5). After a 1 the engine is finished: start
    /// it again at [`Cabac::next_byte`] to go on.
    pub(crate) fn terminate(&mut self) -> bool {
        #[cfg(test)]
        if let Some(bin) = picker::terminate() {
            return bin;
        }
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

    /// Ends a coding tree unit: damaged data that ran past its end stops the slice segment.
    pub(crate) fn check(&self) -> Result<(), Corrupt> {
        #[cfg(test)]
        if picker::unit_ends() {
            return Ok(());
        }
        if self.overrun() { Err(Corrupt) } else { Ok(()) }
    }

    /// The data the engine reads, for PCM samples.
    pub(crate) fn data(&self) -> &'a [u8] {
        #[cfg(test)]
        if let Some(samples) = picker::samples() {
            return samples;
        }
        self.data
    }
}

#[cfg(test)]
mod tests;
