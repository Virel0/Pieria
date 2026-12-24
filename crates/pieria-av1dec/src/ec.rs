//! The symbol decoder (8.2): the arithmetic decoder of a tile's data, the adaptation of the
//! CDFs it reads symbols with, and the literals read through it.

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

/// Adapts `cdf` to `symbol` having been read with it (8.2.6).
#[inline]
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

/// The arithmetic decoder over one tile's bytes.
#[derive(Debug, Clone)]
pub(crate) struct Reader<'a> {
    data: &'a [u8],
    /// The next bit to read, counted from the start of `data`.
    position: usize,
    /// `SymbolValue`, `SymbolRange` and `SymbolMaxBits`.
    value: u32,
    range: u32,
    max_bits: i64,
    /// Whether symbols adapt their CDFs: `disable_cdf_update` is 0.
    adapting: bool,
}

impl<'a> Reader<'a> {
    /// `init_symbol( sz )` over the `sz` bytes of `data`.
    pub(crate) fn new(data: &'a [u8], adapting: bool) -> Self {
        let mut reader = Self {
            data,
            position: 0,
            value: 0,
            range: 1 << 15,
            max_bits: 8 * data.len() as i64 - 15,
            adapting,
        };
        let bits = (data.len() * 8).min(15) as u32;
        let buf = reader.bits(bits);
        reader.value = ((1 << 15) - 1) ^ (buf << (15 - bits));
        reader
    }

    /// `f(n)` for `n` up to 16.
    fn bits(&mut self, n: u32) -> u32 {
        let mut x = 0;
        for _ in 0..n {
            let byte = at(self.data, self.position >> 3);
            x = (x << 1) | u32::from((byte >> (7 - (self.position & 7))) & 1);
            self.position += 1;
        }
        x
    }

    /// Decodes a symbol among `n` with `cdf`, without adapting it.
    fn decode(&mut self, cdf: &[u16], n: usize) -> usize {
        let mut cur = self.range;
        let mut prev;
        let mut symbol = 0;
        loop {
            prev = cur;
            let f = 32768 - u32::from(at(cdf, symbol));
            cur = ((self.range >> 8) * (f >> EC_PROB_SHIFT)) >> (7 - EC_PROB_SHIFT);
            cur += EC_MIN_PROB * (n - symbol - 1) as u32;
            if self.value >= cur || symbol + 1 >= n {
                break;
            }
            symbol += 1;
        }
        // The last symbol's `cur` is 0 in a well-formed CDF, so the loop always ends above
        // it; a CDF that isn't one ends at its last symbol all the same.
        let cur = cur.min(self.value).min(prev);
        self.range = prev - cur;
        self.value -= cur;
        let bits = 15u32.saturating_sub(floor_log2(self.range.max(1)));
        self.range <<= bits;
        let num = i64::from(bits).min(self.max_bits.max(0)) as u32;
        let new = self.bits(num);
        let padded = new << (bits - num);
        self.value = padded ^ (((self.value + 1) << bits) - 1);
        self.max_bits -= i64::from(bits);
        symbol
    }

    /// Whether the symbols stayed within the tile's data: the exit process (8.2.4) allows no
    /// more than 14 bits of padding to have been used.
    pub(crate) fn ended_inside(&self) -> bool {
        self.max_bits >= -14
    }

    /// Whether the tile's data ended as the exit process asks (8.2.4): after the last bit a
    /// symbol took, a 1 and then zeros to the end.
    pub(crate) fn ended_well(&self) -> bool {
        if !self.ended_inside() {
            return false;
        }
        let trailing = self.position as i64 - (self.max_bits + 15).min(15);
        let Ok(trailing) = usize::try_from(trailing) else {
            return false;
        };
        let bit = |at: usize| (at_byte(self.data, at >> 3) >> (7 - (at & 7))) & 1;
        bit(trailing) == 1 && (trailing + 1..self.data.len() * 8).all(|at| bit(at) == 0)
    }
}

/// Byte `i` of `data`, 0 past its end.
fn at_byte(data: &[u8], i: usize) -> u8 {
    at(data, i)
}

impl Symbols for Reader<'_> {
    #[inline]
    fn symbol(&mut self, cdf: &mut [u16]) -> usize {
        let n = cdf.len().saturating_sub(1);
        if n < 2 {
            return 0;
        }
        let symbol = self.decode(cdf, n);
        if self.adapting {
            adapt(cdf, symbol);
        }
        symbol
    }

    #[inline]
    fn bool(&mut self) -> bool {
        self.decode(&[1 << 14, 1 << 15, 0], 2) == 1
    }

    fn failed(&self) -> bool {
        // Far past the end, only padding is being read: the data is damaged.
        self.max_bits < -(1 << 16)
    }
}
