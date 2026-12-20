//! The multi-symbol arithmetic encoder: the mirror of the symbol decoder of section 8.2, with
//! the same CDF adaptation.
//!
//! The specification defines only the decoder. Its state is a range `SymbolRange` and a value
//! `SymbolValue` counted down from the top of the range; written in terms of the bitstream as a
//! binary fraction `C` and the low end `L` of the current interval, the decoder's
//! `SymbolRange - 1 - SymbolValue` is `C - L`. Decoding symbol `s` keeps the part of the range
//! between `cur(s)` and `cur(s - 1)` (the whole range above `cur(0)` for `s = 0`), counted down
//! from the top, so the encoder adds `range - cur(s - 1)` to `L` and keeps
//! `cur(s - 1) - cur(s)` as the range, then shifts both left as the decoder's renormalization
//! does. Bytes are given out, four at a time, once no later addition can reach them but through
//! a carry, which is then added into the bytes already out.
//!
//! The end of the data follows the exit process (8.2.4): after `n` bits have been shifted into
//! the decoder's window, the bit at position `n - 15` must be 1 and every bit after it 0. The
//! encoder picks the value of that form inside the final interval, which a range of at least
//! 2^15 always holds, and writes it up to that 1 and zeros to the byte boundary.

pub(crate) mod tokens;

use crate::restore::code::Bits;

/// `EC_PROB_SHIFT` (3).
const PROB_SHIFT: u32 = 6;
/// `EC_MIN_PROB` (3).
const MIN_PROB: u32 = 4;

/// Where a tile's symbols go as they are found: into the arithmetic coder at once
/// ([`SymbolWriter`]), or into a list it codes later ([`tokens::Tokens`]).
pub(crate) trait Sink: Bits {
    /// `symbol` of the CDF `cdf`, as [`SymbolWriter::symbol`] takes them.
    fn symbol(&mut self, symbol: usize, cdf: &mut [u16]);

    /// One bit at even odds.
    fn bool(&mut self, bit: bool);

    /// A split, for a square with room for its columns but not its rows in the frame
    /// (`split_or_horz`) or, unless `columns`, the other way (`split_or_vert`): coded at the
    /// odds of the partitions that split the square's top half (or left half), summed from
    /// its partition CDF `partition` (8.3.2), which doesn't adapt.
    fn edge_split(&mut self, partition: &[u16], columns: bool);
}

impl Sink for SymbolWriter {
    fn symbol(&mut self, symbol: usize, cdf: &mut [u16]) {
        SymbolWriter::symbol(self, symbol, cdf);
    }

    fn bool(&mut self, bit: bool) {
        SymbolWriter::bool(self, bit);
    }

    fn edge_split(&mut self, partition: &[u16], columns: bool) {
        self.code(1, &split_odds(partition, columns), 2);
    }
}

/// The CDF of a split against none for a square at the frame's edge, from its partition
/// CDF: see [`Sink::edge_split`].
fn split_odds(partition: &[u16], columns: bool) -> [u16; 3] {
    let prob = |k: usize| {
        let hi = u32::from(partition.get(k).copied().unwrap_or(0));
        let lo = u32::from(partition.get(k - 1).copied().unwrap_or(0));
        hi.saturating_sub(lo)
    };
    let kinds: [usize; 6] = if columns {
        [2, 3, 4, 6, 7, 9]
    } else {
        [1, 3, 4, 5, 6, 8]
    };
    let psum: u32 = kinds.iter().map(|&k| prob(k)).sum();
    [((1u32 << 15) - psum) as u16, 1 << 15, 0]
}

/// Arithmetic-codes symbols into the bytes of one tile, at most a budget of them.
#[derive(Debug, Clone)]
pub(crate) struct SymbolWriter {
    out: Vec<u8>,
    /// The most bytes the tile may take, and its buffer hold.
    budget: usize,
    /// Whether the tile ran past `budget`, which makes it unusable.
    over: bool,
    /// Where the coding stands.
    interval: Interval,
    /// Whether CDFs adapt as symbols are coded (`disable_cdf_update` is 0).
    adapt: bool,
}

/// The interval the symbols so far have narrowed the tile's number to. It is passed and
/// given back by value, so that coding a symbol, or a run of them, works on it out of
/// memory.
#[derive(Debug, Clone, Copy)]
struct Interval {
    /// The low end of the interval, less the bytes already out shifted up by `pending`.
    low: u64,
    /// Bits of `low` not yet given out as bytes.
    pending: u32,
    /// `SymbolRange`, between 2^15 and 2^16 - 1 between symbols.
    range: u32,
}

impl SymbolWriter {
    /// A writer for a new tile, as `init_symbol` starts its decoder; `adapt` updates each CDF
    /// after coding with it. The tile may take at most `budget` bytes: its buffer never grows
    /// past that, and a tile that would is refused by [`SymbolWriter::finish`].
    pub(crate) fn new(adapt: bool, budget: usize) -> Self {
        Self {
            out: Vec::new(),
            budget,
            over: false,
            interval: Interval {
                low: 0,
                pending: 15,
                range: 1 << 15,
            },
            adapt,
        }
    }

    /// Codes `symbol` with `cdf`, an array of `N + 1` entries for `N` symbols as section 10.3
    /// lays them out (rising to 32768, then a count), and adapts it as 8.2.6 does.
    pub(crate) fn symbol(&mut self, symbol: usize, cdf: &mut [u16]) {
        let n = cdf.len().saturating_sub(1);
        self.code(symbol, cdf, n);
        if self.adapt {
            adapt(symbol, cdf, n);
        }
    }

    /// One bit at even odds: `read_bool` (8.2.3), whose CDF never adapts.
    pub(crate) fn bool(&mut self, bit: bool) {
        self.interval = self.even(self.interval, bit);
    }

    /// `value`'s low `bits` bits, most significant first: `L(n)` (8.2.5).
    pub(crate) fn literal(&mut self, bits: u32, value: u32) {
        for i in (0..bits).rev() {
            self.bool((value >> i) & 1 == 1);
        }
    }

    /// Codes `symbol` of `n` with `cdf`, without adapting it.
    fn code(&mut self, symbol: usize, cdf: &[u16], n: usize) {
        self.interval = self.narrow(self.interval, symbol, cdf, n);
    }

    /// `at` narrowed to `symbol` of `n` with `cdf`, the bytes that settles given out.
    #[inline(always)]
    fn narrow(&mut self, at: Interval, symbol: usize, cdf: &[u16], n: usize) -> Interval {
        let range = at.range;
        let cur = |s: usize| -> u32 {
            let f = (1u32 << 15).saturating_sub(u32::from(cdf.get(s).copied().unwrap_or(1 << 15)));
            let left = u32::try_from(n.saturating_sub(s + 1)).unwrap_or(0);
            (((range >> 8) * (f >> PROB_SHIFT)) >> (7 - PROB_SHIFT)) + MIN_PROB * left
        };
        // The boundary above is worked out even for the first symbol, which has none:
        // whether a symbol is the first can't be foreseen, and a choice between two
        // numbers costs less than a branch taken wrongly.
        let above = cur(symbol.saturating_sub(1));
        let upper = if symbol == 0 { range } else { above };
        let lower = cur(symbol);
        self.renormalize(Interval {
            low: at.low + u64::from(range - upper),
            range: upper - lower,
            ..at
        })
    }

    /// `at` narrowed to one `bit` at even odds: [`SymbolWriter::narrow`] with the CDF of two
    /// symbols as likely as each other, whose one boundary is at half the range.
    #[inline(always)]
    fn even(&mut self, at: Interval, bit: bool) -> Interval {
        let half = (((at.range >> 8) << (15 - PROB_SHIFT - 1)) >> (7 - PROB_SHIFT)) + MIN_PROB;
        self.renormalize(match bit {
            true => Interval {
                low: at.low + u64::from(at.range - half),
                range: half,
                ..at
            },
            false => Interval {
                range: at.range - half,
                ..at
            },
        })
    }

    /// `at` with its range shifted back up to 15 significant bits, the bytes that are
    /// settled given out.
    #[inline(always)]
    fn renormalize(&mut self, mut at: Interval) -> Interval {
        let shift = at.range.leading_zeros().saturating_sub(16);
        at.range <<= shift;
        at.low <<= shift;
        at.pending += shift;
        // At least 16 bits stay pending: a later symbol adds less than 2^16 to `low`. Four
        // bytes go out at a time, so that whether any does is a rarer question: `low` then
        // holds at most 47 bits and a carry before a shift of at most 15, which 64 bits
        // hold.
        if at.pending >= 48 {
            let top = at.low >> (at.pending - 32);
            self.put(top);
            at.pending -= 32;
            at.low &= (1 << at.pending) - 1;
        }
        at
    }

    /// Gives out the four bytes of `value`, carrying into the bytes before them if it
    /// reached 2^32.
    fn put(&mut self, value: u64) {
        if value > 0xffff_ffff {
            self.carry();
        }
        for byte in (value as u32).to_be_bytes() {
            self.push(byte);
        }
    }

    /// Appends `byte`, growing the buffer by doubling but never past the budget; past it, the
    /// tile is marked as over and the byte dropped.
    fn push(&mut self, byte: u8) {
        let len = self.out.len();
        if len >= self.budget {
            self.over = true;
            return;
        }
        if len == self.out.capacity() {
            self.out.reserve_exact(len.max(64).min(self.budget - len));
        }
        self.out.push(byte);
    }

    /// Adds one to the bytes given out so far, as a number.
    #[cold]
    fn carry(&mut self) {
        for byte in self.out.iter_mut().rev() {
            let (sum, over) = byte.overflowing_add(1);
            *byte = sum;
            if !over {
                return;
            }
        }
    }

    /// Ends the tile (8.2.4) and gives its bytes, or none if they would be more than the
    /// budget.
    pub(crate) fn finish(mut self) -> Option<Vec<u8>> {
        // The value in [low, low + range) whose bit 14 is the trailing one, with zeros below.
        let value = ((self.interval.low + 0x3fff) & !0x7fff) | 0x4000;
        let bits = self.interval.pending - 14;
        let pad = (8 - bits % 8) % 8;
        let total = bits + pad;
        let mut value = (value >> 14) << pad;
        if value >> total != 0 {
            self.carry();
            value &= (1 << total) - 1;
        }
        for k in (0..total / 8).rev() {
            self.push((value >> (8 * k)) as u8);
        }
        (!self.over).then_some(self.out)
    }

    /// The bytes the buffer holds room for.
    #[cfg(test)]
    pub(crate) fn capacity(&self) -> usize {
        self.out.capacity()
    }
}

/// The CDF update of 8.2.6, after coding `symbol` of `n` with `cdf`.
#[inline(always)]
fn adapt(symbol: usize, cdf: &mut [u16], n: usize) {
    let count = cdf.get(n).copied().unwrap_or(0);
    let rate = 3
        + u32::from(count > 15)
        + u32::from(count > 31)
        + (usize::BITS - 1 - n.max(1).leading_zeros()).min(2);
    for (i, p) in cdf.iter_mut().enumerate().take(n.saturating_sub(1)) {
        // Both ways are worked out and one kept, since which it is can't be foreseen.
        let (up, down) = (*p + (((1u16 << 15) - *p) >> rate), *p - (*p >> rate));
        *p = if i >= symbol { up } else { down };
    }
    if let Some(count) = cdf.get_mut(n) {
        *count += u16::from(*count < 32);
    }
}

#[cfg(test)]
pub(crate) mod tests;
