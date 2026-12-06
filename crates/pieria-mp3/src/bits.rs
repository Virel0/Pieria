//! A most-significant-bit-first reader over a byte slice that reads zeros past its end, so that
//! a codeword cut off by damaged data decodes to something instead of failing.

/// Reads bits from a byte slice.
#[derive(Debug, Clone)]
pub(crate) struct Bits<'a> {
    data: &'a [u8],
    /// The bit position.
    pos: usize,
}

impl<'a> Bits<'a> {
    /// A reader at bit `pos` of `data`.
    pub(crate) fn new(data: &'a [u8], pos: usize) -> Self {
        Self { data, pos }
    }

    /// The bit position.
    pub(crate) fn pos(&self) -> usize {
        self.pos
    }

    /// The next 32 bits, without moving.
    pub(crate) fn peek32(&self) -> u32 {
        let byte = self.pos >> 3;
        let mut word = 0u64;
        match self.data.get(byte..byte + 8) {
            Some(eight) => {
                let mut buf = [0u8; 8];
                buf.copy_from_slice(eight);
                word = u64::from_be_bytes(buf);
            }
            None => {
                for (i, b) in self.data.iter().skip(byte).take(8).enumerate() {
                    word |= u64::from(*b) << (56 - 8 * i);
                }
            }
        }
        ((word << (self.pos & 7)) >> 32) as u32
    }

    /// Reads `n` bits, at most 32.
    pub(crate) fn read(&mut self, n: u32) -> u32 {
        if n == 0 {
            return 0;
        }
        let v = self.peek32() >> (32 - n);
        self.pos += n as usize;
        v
    }

    /// Reads one bit.
    pub(crate) fn bit(&mut self) -> bool {
        self.read(1) == 1
    }

    /// Moves on `n` bits.
    pub(crate) fn skip(&mut self, n: usize) {
        self.pos += n;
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
}
