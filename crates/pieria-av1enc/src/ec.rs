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
//! does. Bytes are given out as soon as no later addition can reach them but through a carry,
//! which is then added into the bytes already out.
//!
//! The end of the data follows the exit process (8.2.4): after `n` bits have been shifted into
//! the decoder's window, the bit at position `n - 15` must be 1 and every bit after it 0. The
//! encoder picks the value of that form inside the final interval, which a range of at least
//! 2^15 always holds, and writes it up to that 1 and zeros to the byte boundary.

/// `EC_PROB_SHIFT` (3).
const PROB_SHIFT: u32 = 6;
/// `EC_MIN_PROB` (3).
const MIN_PROB: u32 = 4;

/// Arithmetic-codes symbols into the bytes of one tile, at most a budget of them.
#[derive(Debug, Clone)]
pub(crate) struct SymbolWriter {
    out: Vec<u8>,
    /// The most bytes the tile may take, and its buffer hold.
    budget: usize,
    /// Whether the tile ran past `budget`, which makes it unusable.
    over: bool,
    /// The low end of the interval, less the bytes already out shifted up by `pending`.
    low: u64,
    /// Bits of `low` not yet given out as bytes.
    pending: u32,
    /// `SymbolRange`, between 2^15 and 2^16 - 1 between symbols.
    range: u32,
    /// Whether CDFs adapt as symbols are coded (`disable_cdf_update` is 0).
    adapt: bool,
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
            low: 0,
            pending: 15,
            range: 1 << 15,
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
        self.code(usize::from(bit), &[1 << 14, 1 << 15, 0], 2);
    }

    /// `value`'s low `bits` bits, most significant first: `L(n)` (8.2.5).
    pub(crate) fn literal(&mut self, bits: u32, value: u32) {
        for i in (0..bits).rev() {
            self.bool((value >> i) & 1 == 1);
        }
    }

    /// Codes `symbol` of `n` with `cdf`, without adapting it.
    fn code(&mut self, symbol: usize, cdf: &[u16], n: usize) {
        let range = self.range;
        let cur = |s: usize| -> u32 {
            let f = (1u32 << 15).saturating_sub(u32::from(cdf.get(s).copied().unwrap_or(1 << 15)));
            let left = u32::try_from(n.saturating_sub(s + 1)).unwrap_or(0);
            (((range >> 8) * (f >> PROB_SHIFT)) >> (7 - PROB_SHIFT)) + MIN_PROB * left
        };
        let upper = if symbol == 0 { range } else { cur(symbol - 1) };
        let lower = cur(symbol);
        self.low += u64::from(range - upper);
        self.range = upper - lower;
        self.renormalize();
    }

    /// Shifts the range back up to 15 significant bits and gives out bytes that are settled.
    fn renormalize(&mut self) {
        let shift = self.range.leading_zeros().saturating_sub(16);
        self.range <<= shift;
        self.low <<= shift;
        self.pending += shift;
        // At least 16 bits stay pending: a later symbol adds less than 2^16 to `low`.
        while self.pending >= 24 {
            let top = self.low >> (self.pending - 8);
            self.put(top);
            self.pending -= 8;
            self.low &= (1 << self.pending) - 1;
        }
    }

    /// Gives out the byte `value`, carrying into the bytes before it if it reached 256.
    fn put(&mut self, value: u64) {
        if value > 0xff {
            self.carry();
        }
        self.push(value as u8);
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
        let value = ((self.low + 0x3fff) & !0x7fff) | 0x4000;
        let bits = self.pending - 14;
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
fn adapt(symbol: usize, cdf: &mut [u16], n: usize) {
    let count = cdf.get(n).copied().unwrap_or(0);
    let rate = 3
        + u32::from(count > 15)
        + u32::from(count > 31)
        + (usize::BITS - 1 - n.max(1).leading_zeros()).min(2);
    for (i, p) in cdf.iter_mut().enumerate().take(n.saturating_sub(1)) {
        if i >= symbol {
            *p += ((1u16 << 15) - *p) >> rate;
        } else {
            *p -= *p >> rate;
        }
    }
    if let Some(count) = cdf.get_mut(n) {
        *count += u16::from(*count < 32);
    }
}

#[cfg(test)]
pub(crate) mod tests;
