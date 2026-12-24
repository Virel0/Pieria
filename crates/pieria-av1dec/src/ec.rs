//! The symbol decoder (8.2): the arithmetic decoder of a tile's data, the adaptation of the
//! CDFs it reads symbols with, and the literals read through it.

use crate::simd::symbols::{Cdf4, Four, Part};
use crate::util::{at, floor_log2, put};

/// `EC_PROB_SHIFT` and `EC_MIN_PROB` (3).
const EC_PROB_SHIFT: u32 = 6;
const EC_MIN_PROB: u32 = 4;

/// What the decoder is about to read, for a test's writer that chooses symbols: it may
/// choose a block's coefficients otherwise than its modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hint {
    /// A block's mode info.
    Modes,
    /// A transform block's coefficients.
    Residual,
    /// The next symbol must be below this for the stream to conform.
    Below(usize),
}

/// Where a tile's symbols come from: the arithmetic decoder, or in tests a writer that
/// chooses them.
pub(crate) trait Symbols {
    /// `read_symbol( cdf )`: `cdf` holds the cumulative distribution of N symbols and, last,
    /// the count of symbols read with it.
    fn symbol(&mut self, cdf: &mut [u16]) -> usize;

    /// [`Symbols::symbol`] of the four symbols most coefficients are read as, read with
    /// `four`.
    #[inline(always)]
    fn symbol_of_4<F: Four>(&mut self, _four: F, cdf: &mut Cdf4) -> u32 {
        self.symbol(cdf) as u32
    }

    /// Runs `read`, which reads many symbols, with what reads them held by the function
    /// itself, so that the compiler can keep it in registers.
    #[inline(always)]
    fn held<T>(&mut self, read: impl FnOnce(&mut Self) -> T) -> T
    where
        Self: Sized,
    {
        read(self)
    }

    /// `read_bool( )`.
    fn bool(&mut self) -> bool;

    /// `read_literal( n )`, `L(n)`.
    fn literal(&mut self, n: u32) -> u32 {
        (0..n).fold(0, |x, _| (x << 1) | u32::from(self.bool()))
    }

    /// `NS(n)`: a value below `n` in as few bits as it takes (4.10.10).
    fn non_symmetric(&mut self, n: u32) -> u32 {
        let w = floor_log2(n) + 1;
        let m = (1u32 << w).saturating_sub(n);
        let v = self.literal(w - 1);
        if v < m {
            return v;
        }
        let extra = self.literal(1);
        (v << 1) - m + extra
    }

    /// Says what is read next; only a writer in tests minds.
    #[inline(always)]
    fn hint(&mut self, _hint: Hint) {}

    /// Whether the symbols are being chosen by a test's writer, not read.
    #[inline(always)]
    fn crafting(&self) -> bool {
        false
    }

    /// Asks a test's writer to choose the difference read next so that the vector, `pred`
    /// plus the difference, is one `valid` accepts; `known` is one such vector.
    #[inline(always)]
    fn steer_mv(&mut self, _pred: [i16; 2], _valid: &dyn Fn([i16; 2]) -> bool, _known: [i16; 2]) {}

    /// Whether the data ran out or broke a rule: the tile stops.
    fn failed(&self) -> bool {
        false
    }
}

/// Adapts `cdf` to `symbol` having been read with it (8.2.6), for a test's writer.
#[cfg(test)]
pub(crate) fn adapt(cdf: &mut [u16], symbol: usize) {
    let n = cdf.len().saturating_sub(1);
    let count = at(cdf, n);
    let rate = 3 + u32::from(count > 15) + u32::from(count > 31) + floor_log2(n as u32).min(2);
    for (i, c) in cdf.iter_mut().take(n.saturating_sub(1)).enumerate() {
        if i >= symbol {
            *c += (32768 - *c) >> rate;
        } else {
            *c -= *c >> rate;
        }
    }
    put(cdf, n, count + u16::from(count < 32));
}

/// Adapts `cdf` to `symbol` having been read with it (8.2.6).
#[inline(always)]
fn adapt_fixed<const L: usize>(cdf: &mut [u16; L], symbol: usize) {
    let n = L - 1;
    let count = at(cdf, n);
    let rate = 3 + u32::from(count > 15) + u32::from(count > 31) + floor_log2(n as u32).min(2);
    for (i, c) in cdf.iter_mut().take(n - 1).enumerate() {
        // Up towards 32768 from the symbol on, down towards 0 before it.
        let up = c.wrapping_add((32768 - *c) >> rate);
        let down = c.wrapping_sub(*c >> rate);
        *c = if i >= symbol { up } else { down };
    }
    put(cdf, n, count + u16::from(count < 32));
}

/// The symbol `cdf`, of `L - 1` symbols, gives for `SymbolValue` `value` and `SymbolRange`
/// `range`, and its part of the range. Adapts `cdf` to it if `adapting`.
#[inline(always)]
pub(crate) fn part<const L: usize>(
    cdf: &mut [u16; L],
    value: u32,
    range: u32,
    adapting: bool,
) -> Part {
    let high = range >> 8;
    // Where a symbol's part of the range ends, going down: the first one's part starts at the
    // range itself, and the last one's ends at 0.
    let end = |i: usize, c: u16| {
        let f = 32768 - u32::from(c);
        ((high * (f >> EC_PROB_SHIFT)) >> (7 - EC_PROB_SHIFT)) + EC_MIN_PROB * (L - 2 - i) as u32
    };
    let (mut symbol, mut cur, mut prev) = (0, 0, range);
    for (i, &c) in cdf.iter().take(L - 2).enumerate() {
        let end = end(i, c);
        if L <= 5 {
            // Of few symbols none is likely enough for a branch to be foreseen.
            let past = value < end;
            symbol += u32::from(past);
            prev = if past { end } else { prev };
            cur = if past { cur } else { end.max(cur) };
        } else {
            cur = end;
            if value >= cur {
                break;
            }
            (symbol, prev, cur) = (symbol + 1, cur, 0);
        }
    }
    if adapting {
        adapt_fixed(cdf, symbol as usize);
    }
    Part { symbol, cur, prev }
}

/// Where `SymbolValue` ends in the reader's window: its 16 bits are the top ones.
const VALUE_AT: u32 = 48;

/// The arithmetic decoder over one tile's bytes.
///
/// The specification takes the data's bits into `SymbolValue` as each symbol shifts them in,
/// complemented (8.2.6). Here the window holds `SymbolValue` in its top 16 bits and the
/// complement of the bits that come next below it, so a shift brings them in, and bytes are
/// taken from the data only when the bits below run out. Past the data's end the
/// specification shifts in zeros, whose complement is ones.
#[derive(Debug, Clone)]
pub(crate) struct Reader<'a> {
    data: &'a [u8],
    /// The bytes taken into the window, those past the end of `data` included.
    taken: usize,
    window: u64,
    /// How many bits of the window below `SymbolValue` hold data.
    ahead: i32,
    /// `SymbolRange`.
    range: u32,
    /// Whether symbols adapt their CDFs: `disable_cdf_update` is 0.
    adapting: bool,
}

/// The last bytes of the data, fewer than eight, as the first of a number, zeros after them.
#[cold]
#[inline(never)]
fn last_bytes(bytes: &[u8]) -> u64 {
    let ends = (0..8).rev().map(|i| 8 * i);
    ends.zip(bytes)
        .fold(0, |x, (at, &byte)| x | u64::from(byte) << at)
}

impl<'a> Reader<'a> {
    /// `init_symbol( sz )` over the `sz` bytes of `data`.
    pub(crate) fn new(data: &'a [u8], adapting: bool) -> Self {
        let mut reader = Self {
            data,
            taken: 0,
            window: 0,
            // `SymbolValue` starts with 15 bits, all still to come.
            ahead: -15,
            range: 1 << 15,
            adapting,
        };
        reader.refill();
        reader
    }

    /// Takes as many whole bytes as fit below the window's bits.
    #[inline(always)]
    fn refill(&mut self) {
        let next = self.data.get(self.taken..).unwrap_or_default();
        let bytes = match next.first_chunk::<8>() {
            Some(bytes) => u64::from_be_bytes(*bytes),
            None => last_bytes(next),
        };
        // `ahead` is -15 to -1 here. The bits of the last byte that only fits in part are
        // written too, and written again, the same, with the next refill.
        let fit = VALUE_AT as i32 - self.ahead;
        self.window |= !bytes >> (64 - fit);
        self.taken += (fit >> 3) as usize;
        self.ahead += fit & !7;
    }

    /// `SymbolMaxBits`: the bits of data left, less than 0 where padding was used.
    fn max_bits(&self) -> i64 {
        8 * (self.data.len() as i64 - self.taken as i64) + i64::from(self.ahead)
    }

    /// Takes the symbol whose part of the range is from `cur` up to `prev`.
    #[inline(always)]
    fn take(&mut self, cur: u32, prev: u32) {
        let range = prev.wrapping_sub(cur) & 0xFFFF;
        self.shift(cur, range, (range | 1).ilog2() ^ 15);
    }

    /// Takes a symbol whose part of the range starts at `cur` and has `range`, which `bits`
    /// bring back to 32768 at least.
    #[inline(always)]
    fn shift(&mut self, cur: u32, range: u32, bits: u32) {
        self.range = range << bits;
        self.window = self.window.wrapping_sub(u64::from(cur) << VALUE_AT) << bits;
        self.ahead -= bits as i32;
        if self.ahead < 0 {
            self.refill();
        }
    }

    /// `SymbolValue`.
    #[inline(always)]
    fn value(&self) -> u32 {
        (self.window >> VALUE_AT) as u32
    }

    /// Reads a symbol with `cdf`, and adapts it.
    #[inline(always)]
    fn fixed<const L: usize>(&mut self, cdf: &mut [u16; L]) -> usize {
        let Part { symbol, cur, prev } = part(cdf, self.value(), self.range, self.adapting);
        self.take(cur, prev);
        symbol as usize
    }

    /// Whether the symbols stayed within the tile's data: the exit process (8.2.4) allows no
    /// more than 14 bits of padding to have been used.
    pub(crate) fn ended_inside(&self) -> bool {
        self.max_bits() >= -14
    }

    /// Whether the tile's data ended as the exit process asks (8.2.4): after the last bit a
    /// symbol took, a 1 and then zeros to the end.
    pub(crate) fn ended_well(&self) -> bool {
        if !self.ended_inside() {
            return false;
        }
        // The bits taken into `SymbolValue` that are data, less the 15 it holds.
        let max_bits = self.max_bits();
        let bits = 8 * self.data.len() as i64;
        let trailing = (bits - max_bits).min(bits) - (max_bits + 15).min(15);
        let Ok(trailing) = usize::try_from(trailing) else {
            return false;
        };
        let bit = |i: usize| (at(self.data, i >> 3) >> (7 - (i & 7))) & 1;
        bit(trailing) == 1 && (trailing + 1..self.data.len() * 8).all(|i| bit(i) == 0)
    }
}

/// Calls `$reader.fixed` with `$cdf` as an array of its length, one of those listed.
macro_rules! by_length {
    ($reader:expr, $cdf:expr, $($len:literal)*) => {
        match $cdf.len() {
            $($len => match $cdf.first_chunk_mut::<$len>() {
                Some(cdf) => $reader.fixed(cdf),
                None => 0,
            },)*
            _ => 0,
        }
    };
}

impl Symbols for Reader<'_> {
    fn symbol(&mut self, cdf: &mut [u16]) -> usize {
        // Every length of CDF there is (9.4): 2 to 16 symbols and the count.
        by_length!(self, cdf, 3 4 5 6 7 8 9 10 11 12 13 14 15 17)
    }

    #[inline(always)]
    fn symbol_of_4<F: Four>(&mut self, four: F, cdf: &mut Cdf4) -> u32 {
        let Part { symbol, cur, prev } = four.read(cdf, self.window, self.range, self.adapting);
        self.take(cur, prev);
        symbol
    }

    #[inline(always)]
    fn held<T>(&mut self, read: impl FnOnce(&mut Self) -> T) -> T {
        let mut held = self.clone();
        let read = read(&mut held);
        *self = held;
        read
    }

    #[inline(always)]
    fn bool(&mut self) -> bool {
        let value = self.value();
        // The one threshold of two symbols of 16384 in 32768 each.
        let cur = ((self.range >> 8) << 7) + EC_MIN_PROB;
        let second = value < cur;
        let (cur, prev) = if second { (0, cur) } else { (cur, self.range) };
        // Either part is about half of the range: from 16380 to 32891.
        let range = prev - cur;
        self.shift(cur, range, 2 - (range >> 14));
        second
    }

    #[inline]
    fn failed(&self) -> bool {
        // Far past the end, only padding is being read: the data is damaged.
        self.max_bits() < -(1 << 16)
    }
}

#[cfg(test)]
mod tests;
