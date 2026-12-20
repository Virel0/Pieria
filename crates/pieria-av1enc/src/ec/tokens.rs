//! A tile's symbols as a list, so that finding them and coding them are two steps.
//!
//! Which symbols a tile holds, and which CDF each is coded with, follows from the frame's
//! decisions alone: the contexts of 8.3.2 read the blocks around, never a CDF's values. Only
//! the coding itself is a chain, each symbol narrowing the range the next starts from and
//! adapting the CDF a later one reads. So the symbols can be found on any thread, a part of
//! a tile at a time, into [`Tokens`], and [`SymbolWriter::replay`] then codes them in order
//! with the tile's real CDFs. A token names its CDF by its place among all of them
//! ([`crate::cdf::Cdfs::places`]), which is where the coder finds it
//! ([`crate::cdf::Cdfs::flat`]).

use super::{Interval, Sink, SymbolWriter, adapt, split_odds};
use crate::restore::code::Bits;

/// What a [`Token`] is, in its `n`: bits at even odds, the split of a square at the frame's
/// edge, or (2 and up) a symbol of that many.
mod what {
    /// Up to 16 bits at even odds: the low `symbol` bits of `at`, most significant first.
    pub(super) const BITS: u8 = 0;
    /// A split read as `split_or_horz` or `split_or_vert`: `at` is its partition CDF, and
    /// `symbol` that CDF's symbol count, with [`super::COLUMNS`].
    pub(super) const EDGE: u8 = 1;
}

/// The bit of an edge token's `symbol` that says the square has columns but not rows.
const COLUMNS: u8 = 0x80;

/// How many tokens one allocation holds: 4 KiB, less than the smallest plane an encoder
/// allocates (64 × 64 samples of 2 bytes), so a list never asks for more at once than
/// `Limits::max_allocation` was checked against.
const CHUNK: usize = 1024;

/// One symbol to code: `symbol` with the CDF at `at` of the tile's CDFs, of `n` symbols; or,
/// for an `n` below 2, what [`what`] says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Token {
    at: u16,
    n: u8,
    symbol: u8,
}

/// A list of symbols, in coding order, to be coded later. The CDFs it is given must be
/// [`crate::cdf::Cdfs::places`]' (or parts of them): it reads from each where it lies, and
/// changes none.
#[derive(Debug, Clone, Default)]
pub(crate) struct Tokens {
    /// The chunks that are full, in order.
    full: Vec<Vec<Token>>,
    /// The chunk being filled.
    last: Vec<Token>,
}

impl Tokens {
    #[inline]
    fn push(&mut self, token: Token) {
        if self.last.len() == self.last.capacity() {
            self.next_chunk();
        }
        self.last.push(token);
    }

    /// Puts the chunk being filled, now full, with the others and starts another.
    #[cold]
    fn next_chunk(&mut self) {
        let full = std::mem::replace(&mut self.last, Vec::with_capacity(CHUNK));
        if !full.is_empty() {
            self.full.push(full);
        }
    }

    /// The symbols, in order.
    fn iter(&self) -> impl Iterator<Item = &Token> {
        self.full.iter().chain([&self.last]).flatten()
    }

    /// How many symbols are listed.
    pub(crate) fn len(&self) -> usize {
        self.full.len() * CHUNK + self.last.len()
    }
}

impl Sink for Tokens {
    fn symbol(&mut self, symbol: usize, cdf: &mut [u16]) {
        self.push(Token {
            at: cdf.first().copied().unwrap_or(0),
            n: cdf.len().saturating_sub(1) as u8,
            symbol: symbol as u8,
        });
    }

    fn bool(&mut self, bit: bool) {
        self.literal(1, u32::from(bit));
    }

    fn edge_split(&mut self, partition: &[u16], columns: bool) {
        let n = partition.len().saturating_sub(1) as u8;
        self.push(Token {
            at: partition.first().copied().unwrap_or(0),
            n: what::EDGE,
            symbol: n | if columns { COLUMNS } else { 0 },
        });
    }
}

impl Bits for Tokens {
    fn literal(&mut self, bits: u32, value: u32) {
        let mut left = bits.min(32);
        while left > 0 {
            let take = left.min(16);
            left -= take;
            self.push(Token {
                at: (value >> left) as u16,
                n: what::BITS,
                symbol: take as u8,
            });
        }
    }
}

impl SymbolWriter {
    /// Codes `tokens` in order with `cdfs`, the tile's CDFs laid out as
    /// [`crate::cdf::Cdfs::flat`] gives them, adapting them as [`SymbolWriter::symbol`]
    /// does. A token whose CDF isn't in `cdfs` marks the tile unusable.
    pub(crate) fn replay(&mut self, tokens: &Tokens, cdfs: &mut [u16]) {
        // The interval stays out of memory from one token to the next: it is the chain
        // every symbol of the tile hangs on.
        let mut at = self.interval;
        for token in tokens.iter() {
            let place = usize::from(token.at);
            at = match token.n {
                what::BITS => {
                    let mut at = at;
                    for i in (0..u32::from(token.symbol)).rev() {
                        at = self.even(at, (token.at >> i) & 1 == 1);
                    }
                    at
                }
                what::EDGE => {
                    let n = usize::from(token.symbol & !COLUMNS);
                    let odds = cdfs.get(place..=place + n);
                    let odds = odds.map(|cdf| split_odds(cdf, token.symbol & COLUMNS != 0));
                    self.over |= odds.is_none();
                    self.narrow(at, 1, &odds.unwrap_or([1 << 14, 1 << 15, 0]), 2)
                }
                // The lengths a tile's CDFs have, each with its own code.
                2 => self.sized::<3>(at, token, cdfs),
                3 => self.sized::<4>(at, token, cdfs),
                4 => self.sized::<5>(at, token, cdfs),
                5 => self.sized::<6>(at, token, cdfs),
                7 => self.sized::<8>(at, token, cdfs),
                9 => self.sized::<10>(at, token, cdfs),
                10 => self.sized::<11>(at, token, cdfs),
                11 => self.sized::<12>(at, token, cdfs),
                12 => self.sized::<13>(at, token, cdfs),
                13 => self.sized::<14>(at, token, cdfs),
                14 => self.sized::<15>(at, token, cdfs),
                16 => self.sized::<17>(at, token, cdfs),
                n => match cdfs.get_mut(place..=place + usize::from(n)) {
                    Some(cdf) => self.one(at, usize::from(token.symbol), cdf),
                    None => {
                        self.over = true;
                        at
                    }
                },
            };
        }
        self.interval = at;
    }

    /// `at` after `token`, whose CDF has `L` entries.
    #[inline(always)]
    fn sized<const L: usize>(&mut self, at: Interval, token: &Token, cdfs: &mut [u16]) -> Interval {
        let cdf = cdfs.get_mut(usize::from(token.at)..);
        match cdf.and_then(|c| c.first_chunk_mut::<L>()) {
            Some(cdf) => self.one(at, usize::from(token.symbol), cdf),
            None => {
                self.over = true;
                at
            }
        }
    }

    /// `at` after `symbol` coded with `cdf`, which adapts.
    #[inline(always)]
    fn one(&mut self, at: Interval, symbol: usize, cdf: &mut [u16]) -> Interval {
        let n = cdf.len() - 1;
        let at = self.narrow(at, symbol, cdf, n);
        if self.adapt {
            adapt(symbol, cdf, n);
        }
        at
    }
}

#[cfg(test)]
mod tests;
