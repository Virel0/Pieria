//! The boolean encoder (RFC 6386, 7.3), and a source of symbols that chooses each and encodes it.

use crate::boolean::{Bits, What};

/// Random numbers that follow from a seed.
#[derive(Debug, Clone)]
pub(crate) struct Rng(u64);

impl Rng {
    pub(crate) fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x2545_F491_4F6C_DD1D) | 1)
    }

    /// A number less than `n`.
    pub(crate) fn below(&mut self, n: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (((self.0 >> 32) * u64::from(n)) >> 32) as u32
    }

    /// Whether something that happens `n` times in 100 does.
    pub(crate) fn percent(&mut self, n: u32) -> bool {
        self.below(100) < n
    }

    /// Another source of numbers.
    pub(crate) fn fork(&mut self) -> Self {
        let high = u64::from(self.below(u32::MAX));
        Self::new(high << 32 | u64::from(self.below(u32::MAX)))
    }
}

/// How symbols are chosen.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Taste {
    /// How often in 100 a mode's bit, a vector's, and a coefficient's is chosen without regard to how
    /// likely it is.
    pub(crate) modes: u32,
    pub(crate) mvs: u32,
    pub(crate) tokens: u32,
    /// How often in 100 a block ends at each place where it may, beyond what is likely.
    pub(crate) end: u32,
}

impl Default for Taste {
    fn default() -> Self {
        Self {
            modes: 30,
            mvs: 5,
            tokens: 2,
            end: 50,
        }
    }
}

/// Chooses bits and encodes them.
#[derive(Debug, Clone)]
pub(crate) struct Writer {
    rng: Rng,
    taste: Taste,
    what: What,
    out: Vec<u8>,
    range: u32,
    bottom: u32,
    /// How many shifts are left before a byte is out.
    left: u32,
}

impl Writer {
    pub(crate) fn new(rng: Rng, taste: Taste) -> Self {
        Self {
            rng,
            taste,
            what: What::Modes,
            out: Vec::new(),
            range: 255,
            bottom: 0,
            left: 24,
        }
    }

    /// Adds 1 to the bytes written.
    fn carry(&mut self) {
        for byte in self.out.iter_mut().rev() {
            *byte = byte.wrapping_add(1);
            if *byte != 0 {
                break;
            }
        }
    }

    /// Encodes `bit`, whose probability of being false is `p` in 256.
    pub(crate) fn put(&mut self, p: u8, bit: bool) {
        let split = 1 + (((self.range - 1) * u32::from(p)) >> 8);
        if bit {
            let (bottom, over) = self.bottom.overflowing_add(split);
            self.bottom = bottom;
            self.range -= split;
            if over {
                self.carry();
            }
        } else {
            self.range = split;
        }
        while self.range < 128 {
            self.range <<= 1;
            if self.bottom & (1 << 31) != 0 {
                self.carry();
            }
            self.bottom <<= 1;
            self.left -= 1;
            if self.left == 0 {
                self.out.push((self.bottom >> 24) as u8);
                self.bottom &= 0xFF_FFFF;
                self.left = 8;
            }
        }
    }

    /// Encodes the `n` bits of `value`.
    pub(crate) fn put_literal(&mut self, n: u32, value: u32) {
        for i in (0..n).rev() {
            self.put(128, value >> i & 1 != 0);
        }
    }

    /// Encodes a flag and, if there is a `value`, its `n` bits and its sign.
    pub(crate) fn put_optional(&mut self, n: u32, value: Option<i32>) {
        self.put(128, value.is_some());
        if let Some(value) = value {
            self.put_literal(n, value.unsigned_abs());
            self.put(128, value < 0);
        }
    }

    /// The bytes, with enough after the last symbol that no decoder reads past them.
    pub(crate) fn finish(mut self) -> Vec<u8> {
        self.put_literal(32, 0);
        self.out
    }
}

impl Bits for Writer {
    fn read(&mut self, p: u8) -> bool {
        let free = match self.what {
            What::Modes => self.taste.modes,
            What::Mv => self.taste.mvs,
            What::Token | What::End => self.taste.tokens,
        };
        let bit = if self.what == What::End && self.rng.percent(self.taste.end) {
            false
        } else if self.rng.percent(free) {
            self.rng.percent(50)
        } else {
            self.rng.below(256) >= u32::from(p)
        };
        self.put(p, bit);
        bit
    }

    fn overrun(&self) -> bool {
        false
    }

    fn about(&mut self, what: What) {
        self.what = what;
    }
}
