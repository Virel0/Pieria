//! A most-significant-bit-first reader over a byte slice that reads zeros past its end, so that
//! a codeword cut off by damaged data decodes to something instead of failing.
//!
//! It keeps the next bits in a 64-bit word, topped up 32 bits at a time from the bytes after
//! them, so taking bits shifts a register rather than loading from memory: Huffman decoding
//! takes a few bits at a time, each codeword's length known only once the one before is read.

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
    /// A reader at bit `pos` of `data`.
    pub(crate) fn new(data: &'a [u8], pos: usize) -> Self {
        let mut bits = Self {
            data,
            next: pos >> 3,
            word: 0,
            avail: 0,
        };
        bits.refill();
        bits.take((pos & 7) as u32);
        bits
    }

    /// The bit position.
    pub(crate) fn pos(&self) -> usize {
        self.next * 8 - self.avail as usize
    }

    /// Tops the word up to at least 32 bits.
    #[inline(always)]
    pub(crate) fn refill(&mut self) {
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

    /// The next bits, highest first, at least 32 of them the stream's after a `refill`.
    #[inline(always)]
    pub(crate) fn word(&self) -> u64 {
        self.word
    }

    /// Moves on `n` bits, at most those in the word.
    #[inline(always)]
    pub(crate) fn take(&mut self, n: u32) {
        let n = n.min(self.avail);
        self.word = self.word.checked_shl(n).unwrap_or(0);
        self.avail -= n;
    }

    /// Reads `n` bits, at most 32.
    pub(crate) fn read(&mut self, n: u32) -> u32 {
        if n == 0 {
            return 0;
        }
        self.refill();
        let n = n.min(32);
        let v = (self.word >> (64 - n)) as u32;
        self.take(n);
        v
    }

    /// Reads one bit.
    pub(crate) fn bit(&mut self) -> bool {
        self.read(1) == 1
    }

    /// Moves on `n` bits.
    pub(crate) fn skip(&mut self, n: usize) {
        *self = Self::new(self.data, self.pos() + n);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_across_bytes_and_past_the_end() {
        let mut b = Bits::new(&[0b1010_1100, 0b0101_0011, 0xFF], 0);
        assert_eq!(b.read(3), 0b101);
        assert_eq!(b.read(7), 0b011_0001);
        assert!(!b.bit());
        assert_eq!(b.read(13), 0b1_0011_1111_1111);
        assert_eq!(b.read(8), 0);
        assert_eq!(b.pos(), 32);
    }

    #[test]
    fn starts_mid_byte_and_reads_whole_words() {
        let data = [0x12, 0x34, 0x56, 0x78, 0x9A, 0xBC, 0xDE, 0xF0, 0x11];
        let mut b = Bits::new(&data, 4);
        assert_eq!(b.read(32), 0x2345_6789);
        assert_eq!(b.read(32), 0xABCD_EF01);
        assert_eq!(b.pos(), 68);
        b.skip(4);
        assert_eq!(b.read(8), 0);
        assert_eq!(b.pos(), 80);
    }
}
