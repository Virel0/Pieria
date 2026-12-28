//! A source of symbols that chooses them ([`Chooser`]): each bit the reader asks for is
//! picked at random, coded with the probability the reader gives, and handed back, so that
//! the reader's own code writes a tile or a compressed header it would read the same way.

use super::bits::BoolEncoder;
use crate::boolean::{Bits, What};
use crate::tile::BLOCK_8X8;

/// Random numbers that are the same for the same seed everywhere (xorshift).
#[derive(Debug, Clone)]
pub(crate) struct Rng(pub(crate) u64);

impl Rng {
    /// The next number below `n`.
    pub(crate) fn below(&mut self, n: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 32) as u32) % n
    }

    /// A flag set `percent` times in 100.
    pub(crate) fn chance(&mut self, percent: u32) -> bool {
        self.below(100) < percent
    }
}

/// How symbols are chosen.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Taste {
    /// Never splits an 8x8 block, as a segment that skips needs (7.4.11).
    pub(crate) whole_8x8: bool,
    /// How many probabilities in 256 the compressed header changes.
    pub(crate) deltas: u32,
}

impl Default for Taste {
    fn default() -> Self {
        Self {
            whole_8x8: false,
            deltas: 4,
        }
    }
}

/// Chooses symbols and codes them.
#[derive(Debug, Clone)]
pub(crate) struct Chooser {
    pub(crate) enc: BoolEncoder,
    /// Which tile's symbols it chooses; none for a compressed header's.
    pub(crate) tile: Option<usize>,
    rng: Rng,
    taste: Taste,
    what: What,
    /// How many bits were chosen since `what` was said.
    since: u32,
    /// How many ones were chosen in a row.
    ones: u32,
}

impl Chooser {
    pub(crate) fn new(rng: Rng, taste: Taste, tile: Option<usize>) -> Self {
        Self {
            enc: BoolEncoder::default(),
            tile,
            rng,
            taste,
            what: What::Other,
            since: 0,
            ones: 0,
        }
    }

    /// A bit that is 0 `zero` times in 256.
    fn bit(&mut self, zero: u32) -> bool {
        self.rng.below(256) >= zero
    }
}

impl Bits for Chooser {
    fn read(&mut self, p: u8) -> bool {
        let p32 = u32::from(p);
        let bit = match self.what {
            What::Partition(BLOCK_8X8) if self.taste.whole_8x8 && self.since == 0 => false,
            // Flatter than the probabilities, so that every shape comes.
            What::Partition(_) | What::Other => self.bit((p32 + 128) / 2),
            // Short vectors mostly: the classes are a chain of ones.
            What::Mv => self.bit(190),
            // No long run of ones: the largest tokens, with a quantizer step, would leave
            // the range a conformant stream keeps its coefficients in (8.6.2).
            What::Tokens => self.ones < 5 && self.bit(p32),
            What::Delta if p == 252 => self.bit(256 - self.taste.deltas),
            What::Delta => self.bit(128),
        };
        self.since += 1;
        self.ones = if bit { self.ones + 1 } else { 0 };
        self.enc.put(bit, p);
        bit
    }

    fn overrun(&self) -> bool {
        false
    }

    fn about(&mut self, what: What) {
        self.what = what;
        self.since = 0;
    }
}
