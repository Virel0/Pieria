//! Writing bits: the uncompressed header's, most significant first ([`BitWriter`]), and the
//! boolean encoder whose output the boolean decoder of 9.2 reads back ([`BoolEncoder`]).

/// Bits written most significant first.
#[derive(Debug, Default)]
pub(crate) struct BitWriter {
    pub(crate) bytes: Vec<u8>,
    bits: usize,
}

impl BitWriter {
    /// Writes the low `n` bits of `value`.
    pub(crate) fn put(&mut self, value: u32, n: u32) {
        for i in (0..n).rev() {
            if self.bits.is_multiple_of(8) {
                self.bytes.push(0);
            }
            let bit = ((value >> i) & 1) as u8;
            *self.bytes.last_mut().unwrap() |= bit << (7 - self.bits % 8);
            self.bits += 1;
        }
    }

    /// Writes a flag.
    pub(crate) fn flag(&mut self, flag: bool) {
        self.put(u32::from(flag), 1);
    }

    /// Writes `su(n)`: `n` bits of magnitude, then the sign.
    pub(crate) fn signed(&mut self, value: i32, n: u32) {
        self.put(value.unsigned_abs(), n);
        self.flag(value < 0);
    }
}

/// The boolean encoder: the interval `[low, low + range)` narrowed by each bit, the bits of
/// `low` that can no longer change written out.
#[derive(Debug, Clone)]
pub(crate) struct BoolEncoder {
    out: Vec<u8>,
    /// The bits of `low` not written yet, `kept` of them.
    low: u64,
    kept: u32,
    range: u32,
}

impl Default for BoolEncoder {
    fn default() -> Self {
        let mut e = Self {
            out: Vec::new(),
            low: 0,
            kept: 8,
            range: 255,
        };
        // The marker bit (9.2.1).
        e.put(false, 128);
        e
    }
}

impl BoolEncoder {
    /// Codes `bit`, 0 with probability `p` in 256.
    pub(crate) fn put(&mut self, bit: bool, p: u8) {
        let split = 1 + (((self.range - 1) * u32::from(p)) >> 8);
        if bit {
            self.low += u64::from(split);
            self.range -= split;
        } else {
            self.range = split;
        }
        if self.low >> self.kept != 0 {
            // A carry into the bytes written already.
            self.low &= (1 << self.kept) - 1;
            for byte in self.out.iter_mut().rev() {
                *byte = byte.wrapping_add(1);
                if *byte != 0 {
                    break;
                }
            }
        }
        let shift = self.range.leading_zeros() - 24;
        self.range <<= shift;
        self.low <<= shift;
        self.kept += shift;
        while self.kept >= 24 {
            self.kept -= 8;
            self.out.push((self.low >> self.kept) as u8);
            self.low &= (1 << self.kept) - 1;
        }
    }

    /// The bytes coded: every bit of `low`, then padding that isn't a superframe marker
    /// (9.2.3).
    pub(crate) fn finish(mut self) -> Vec<u8> {
        let pad = (8 - self.kept % 8) % 8;
        self.low <<= pad;
        self.kept += pad;
        while self.kept > 0 {
            self.kept -= 8;
            self.out.push((self.low >> self.kept) as u8);
            self.low &= (1 << self.kept) - 1;
        }
        if self.out.last().is_some_and(|b| b & 0xE0 == 0xC0) {
            self.out.push(0);
        }
        self.out
    }
}
