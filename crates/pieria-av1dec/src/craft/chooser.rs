//! The writer side of the symbol decoder: a tile's symbols chosen at random and coded so
//! that the symbol decoder (8.2) reads them back. It is the decoder's arithmetic turned
//! round: where the decoder subtracts the start of a symbol's part of the range from its
//! value, this adds it to a running low end, and the bits written are the complement of that
//! low end, as the decoder reads its value complemented.

use crate::ec::{Hint, Symbols, adapt};
use crate::util::at;

/// A small random number generator (xorshift64*), so streams depend on their seed alone.
#[derive(Debug, Clone)]
pub(crate) struct Rng(u64);

impl Rng {
    pub(crate) fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub(crate) fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 16
    }

    /// A value below `n`.
    pub(crate) fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }

    /// True once in `n` times.
    pub(crate) fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }
}

/// How symbols are chosen.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Taste {
    /// Out of 100 symbols, how many follow their CDF's probabilities; the rest are any
    /// symbol alike.
    pub(crate) likely: u64,
    /// The same while a block's coefficients are read: near 100 keeps residuals as small as
    /// an encoder's.
    pub(crate) likely_residual: u64,
}

/// A tile's symbols being chosen and written.
#[derive(Debug, Clone)]
pub(crate) struct Chooser {
    rng: Rng,
    taste: Taste,
    in_residual: bool,
    /// What the next symbol must be below, if a hint said.
    below: Option<usize>,
    /// The symbols to choose next, when a vector's difference is steered.
    script: std::collections::VecDeque<usize>,
    adapting: bool,
    /// The bytes of the low end already settled, complemented when the tile ends.
    out: Vec<u8>,
    /// The low end's last bits: a window of 15, and `pending` more above them that haven't
    /// filled a byte yet.
    low: u64,
    pending: u32,
    range: u32,
}

impl Chooser {
    /// A writer whose choices start from `seed`.
    pub(crate) fn new(seed: u64, taste: Taste, adapting: bool) -> Self {
        Self {
            rng: Rng::new(seed),
            taste,
            in_residual: false,
            below: None,
            script: std::collections::VecDeque::new(),
            adapting,
            out: Vec::new(),
            low: 0,
            pending: 0,
            range: 1 << 15,
        }
    }

    /// Where symbol `s` of `n` starts in the range, as the decoder works it out; the range
    /// itself for a symbol before the first.
    fn start(&self, cdf: &[u16], n: usize, s: Option<usize>) -> u32 {
        let Some(s) = s else {
            return self.range;
        };
        let f = 32768 - u32::from(at(cdf, s));
        (((self.range >> 8) * (f >> 6)) >> 1) + 4 * (n - s - 1) as u32
    }

    /// Adds `amount` to the bytes settled, carrying upwards.
    fn carry(&mut self, amount: u64) {
        let mut carry = amount;
        for byte in self.out.iter_mut().rev() {
            if carry == 0 {
                break;
            }
            let sum = u64::from(*byte) + carry;
            *byte = sum as u8;
            carry = sum >> 8;
        }
    }

    /// Codes symbol `s` of the `n` that `cdf` describes.
    fn code(&mut self, cdf: &[u16], n: usize, s: usize) {
        let cur = self.start(cdf, n, Some(s));
        let prev = self.start(cdf, n, s.checked_sub(1));
        self.low += u64::from(cur);
        self.range = prev - cur;
        // The range may be twice the window, so the sum may carry more than one.
        self.carry(self.low >> (15 + self.pending));
        self.low &= (1 << (15 + self.pending)) - 1;
        let bits = 15 - (31 - self.range.leading_zeros());
        self.range <<= bits;
        self.low <<= bits;
        self.pending += bits;
        while self.pending >= 8 {
            self.pending -= 8;
            self.out.push((self.low >> (15 + self.pending)) as u8);
            self.low &= (1 << (15 + self.pending)) - 1;
        }
    }

    /// Ends the tile: its bytes, closed as the exit process asks (8.2.4), with a one after
    /// the last bit the symbols need and zeros to the end of the byte.
    pub(crate) fn finish(mut self) -> Vec<u8> {
        // The value the decoder ends on has a window of 0 then ones (the complement of the
        // closing one and its zeros): the least such value not below the low end.
        let top = (self.low + 16384) >> 15;
        self.carry(top >> self.pending);
        let top = top & ((1 << self.pending) - 1);
        let mut bytes: Vec<u8> = self.out.iter().map(|b| !b).collect();
        // The pending bits complemented, the closing one, and zeros.
        let last = ((!top & ((1 << self.pending) - 1)) << 1) | 1;
        bytes.push((last << (7 - self.pending)) as u8);
        bytes
    }

    /// Chooses among `n` symbols: by `cdf`'s probabilities, or any alike.
    fn choose(&mut self, cdf: &[u16], n: usize) -> usize {
        if let Some(symbol) = self.script.pop_front() {
            self.below = None;
            return symbol.min(n - 1);
        }
        if let Some(limit) = self.below.take() {
            return self.rng.below(limit.min(n) as u64) as usize;
        }
        let likely = if self.in_residual {
            self.taste.likely_residual
        } else {
            self.taste.likely
        };
        if self.rng.below(100) >= likely {
            return self.rng.below(n as u64) as usize;
        }
        let point = self.rng.below(32768) as u16;
        cdf.iter()
            .take(n - 1)
            .position(|&c| point < c)
            .unwrap_or(n - 1)
    }
}

impl Symbols for Chooser {
    fn symbol(&mut self, cdf: &mut [u16]) -> usize {
        let n = cdf.len().saturating_sub(1);
        if n < 2 {
            return 0;
        }
        let s = self.choose(cdf, n);
        self.code(cdf, n, s);
        if self.adapting {
            adapt(cdf, s);
        }
        s
    }

    fn bool(&mut self) -> bool {
        let bit = self.rng.one_in(2);
        self.code(&[1 << 14, 1 << 15, 0], 2, usize::from(bit));
        bit
    }

    fn crafting(&self) -> bool {
        true
    }

    fn steer_mv(&mut self, pred: [i16; 2], valid: &dyn Fn([i16; 2]) -> bool, known: [i16; 2]) {
        // A vector of whole samples somewhere up and to either side, or the known one.
        let mut target = known;
        for _ in 0..40 {
            let row = -8 * self.rng.below(160) as i16;
            let col = 8 * (self.rng.below(400) as i16 - 200);
            let mv = [pred[0].wrapping_add(row), pred[1].wrapping_add(col)];
            if valid(mv) {
                target = mv;
                break;
            }
        }
        let diff = [0, 1].map(|i| i32::from(target[i]) - i32::from(pred[i]));
        // mv_joint, then for each component that changes: mv_sign, mv_class, and the bits of
        // its whole samples (an intra block copy's vector has no fraction).
        self.script.clear();
        self.script
            .push_back(usize::from(diff[0] != 0) * 2 + usize::from(diff[1] != 0));
        for d in diff.into_iter().filter(|&d| d != 0) {
            self.script.push_back(usize::from(d < 0));
            let whole = (d.unsigned_abs() / 8) as usize;
            if whole <= 2 {
                self.script.extend([0, whole - 1]);
            } else {
                let class = (usize::BITS - 1 - (whole - 1).leading_zeros()) as usize;
                let rest = whole - 1 - (1 << class);
                self.script.push_back(class);
                self.script.extend((0..class).map(|i| (rest >> i) & 1));
            }
        }
    }

    fn hint(&mut self, hint: Hint) {
        match hint {
            Hint::Modes => self.in_residual = false,
            Hint::Residual => self.in_residual = true,
            Hint::Below(limit) => self.below = Some(limit),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ec::Reader;

    #[test]
    fn the_symbol_decoder_reads_back_what_was_chosen() {
        for seed in 0..200u64 {
            let taste = Taste {
                likely: 50,
                likely_residual: 100,
            };
            let mut chooser = Chooser::new(seed, taste, true);
            let mut cdfs = [
                vec![16384u16, 32768, 0],
                vec![4000, 9000, 20000, 32768, 0],
                vec![32000, 32700, 32768, 0],
            ];
            let start = cdfs.clone();
            let count = 1 + (seed as usize * 7) % 300;
            let mut written = Vec::new();
            for i in 0..count {
                if i % 5 == 4 {
                    written.push(chooser.literal(3) as usize);
                } else {
                    written.push(chooser.symbol(&mut cdfs[i % 3]));
                }
            }
            let bytes = chooser.finish();
            let mut reader = Reader::new(&bytes, true);
            let mut cdfs = start;
            for (i, &want) in written.iter().enumerate() {
                let got = if i % 5 == 4 {
                    reader.literal(3) as usize
                } else {
                    reader.symbol(&mut cdfs[i % 3])
                };
                assert_eq!(got, want, "seed {seed} symbol {i} of {count}");
            }
            assert!(
                reader.ended_well(),
                "seed {seed}: {count} symbols in {} bytes",
                bytes.len()
            );
        }
    }
}
