//! A most-significant-bit-first reader over one frame that reads zeros past its end; the frame
//! decoder checks at the end whether it read past it.
//!
//! The next bits sit in a 64-bit word, topped up 32 bits at a time, so the entropy decoder's
//! prefixes and remainders come from a register.

/// Reads bits from a byte slice.
#[derive(Debug, Clone)]
pub(crate) struct Bits<'a> {
    data: &'a [u8],
    /// The byte the next top-up starts at.
    next: usize,
    /// The next `avail` bits, highest first, zeros below them.
    word: u64,
    avail: u32,
}

impl<'a> Bits<'a> {
    /// A reader at the start of `data`.
    pub(crate) fn new(data: &'a [u8]) -> Self {
        let mut bits = Self {
            data,
            next: 0,
            word: 0,
            avail: 0,
        };
        bits.refill();
        bits
    }

    /// The bit position.
    pub(crate) fn pos(&self) -> usize {
        self.next * 8 - self.avail as usize
    }

    /// Whether the reader went past the end of its data.
    pub(crate) fn overran(&self) -> bool {
        self.pos() > self.data.len() * 8
    }

    /// Tops the word up to at least 32 bits.
    #[inline(always)]
    fn refill(&mut self) {
        if self.avail < 32 {
            let four = match self.data.get(self.next..self.next + 4) {
                Some(&[a, b, c, d]) => u32::from_be_bytes([a, b, c, d]),
                _ => self
                    .data
                    .iter()
                    .skip(self.next)
                    .take(4)
                    .enumerate()
                    .fold(0u32, |w, (i, b)| w | u32::from(*b) << (24 - 8 * i)),
            };
            self.word |= u64::from(four) << (32 - self.avail);
            self.avail += 32;
            self.next += 4;
        }
    }

    /// The next 32 bits, highest first, without moving on.
    #[inline(always)]
    pub(crate) fn peek32(&mut self) -> u32 {
        self.refill();
        (self.word >> 32) as u32
    }

    /// Moves on `n` bits, at most 32.
    #[inline(always)]
    pub(crate) fn skip(&mut self, n: u32) {
        self.refill();
        let n = n.min(self.avail);
        self.word = self.word.checked_shl(n).unwrap_or(0);
        self.avail -= n;
    }

    /// Reads `n` bits, at most 32.
    #[inline(always)]
    pub(crate) fn read(&mut self, n: u32) -> u32 {
        if n == 0 {
            return 0;
        }
        let n = n.min(32);
        let v = (u64::from(self.peek32()) >> (32 - n)) as u32;
        self.skip(n);
        v
    }

    /// Reads `n` bits, at most 32, as a two's complement number.
    pub(crate) fn signed(&mut self, n: u32) -> i32 {
        let v = self.read(n);
        let unused = 32 - n.clamp(1, 32);
        ((v << unused) as i32) >> unused
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_across_bytes_and_past_the_end() {
        let mut b = Bits::new(&[0b1010_1100, 0b0101_0011, 0xFF]);
        assert_eq!(b.read(3), 0b101);
        assert_eq!(b.read(7), 0b011_0001);
        assert_eq!(b.signed(4), 4);
        assert!(!b.overran());
        assert_eq!(b.read(10), 0x3FF);
        assert_eq!(b.pos(), 24);
        assert!(!b.overran());
        assert_eq!(b.read(1), 0);
        assert!(b.overran());
    }

    #[test]
    fn reads_whole_words() {
        let data = [0x12, 0x34, 0x56, 0x78, 0x9A, 0xBC, 0xDE, 0xF0, 0x11];
        let mut b = Bits::new(&data);
        b.skip(5);
        assert_eq!(b.read(32), 0x468A_CF13);
        assert_eq!(b.peek32(), 0x579B_DE02);
        assert_eq!(b.signed(2), 1);
        assert_eq!(b.signed(3), 2);
    }
}
