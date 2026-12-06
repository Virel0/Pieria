//! A least-significant-bit-first reader over a bitstream sub-block, as WavPack's bitstreams are
//! written (`docs/observations/wavpack-entropy.md`): the first bit is a byte's lowest, and a
//! value of several bits comes lowest bit first. Past the end it reads zeros, and says so.

/// Reads bits from a byte slice.
#[derive(Debug, Clone)]
pub(crate) struct Bits<'a> {
    data: &'a [u8],
    /// The byte the next top-up starts at.
    next: usize,
    /// The next `avail` bits, the next one lowest.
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

    /// Whether the reader went past the end of its data.
    pub(crate) fn overran(&self) -> bool {
        self.next * 8 - self.avail as usize > self.data.len() * 8
    }

    /// Tops the word up to at least 32 bits.
    #[inline(always)]
    fn refill(&mut self) {
        if self.avail < 32 {
            let four = match self.data.get(self.next..self.next + 4) {
                Some(&[a, b, c, d]) => u32::from_le_bytes([a, b, c, d]),
                _ => self
                    .data
                    .iter()
                    .skip(self.next)
                    .take(4)
                    .enumerate()
                    .fold(0u32, |w, (i, b)| w | u32::from(*b) << (8 * i)),
            };
            self.word |= u64::from(four) << self.avail;
            self.avail += 32;
            self.next += 4;
        }
    }

    /// The next 32 bits, the next one lowest, without moving on.
    #[inline(always)]
    pub(crate) fn peek32(&mut self) -> u32 {
        self.refill();
        self.word as u32
    }

    /// Moves on `n` bits, at most 32.
    #[inline(always)]
    pub(crate) fn skip(&mut self, n: u32) {
        self.refill();
        let n = n.min(32);
        self.word >>= n;
        self.avail -= n;
    }

    /// Reads one bit.
    #[inline(always)]
    pub(crate) fn bit(&mut self) -> bool {
        let b = self.peek32() & 1 == 1;
        self.skip(1);
        b
    }

    /// Reads `n` bits, at most 32, the first lowest.
    #[inline(always)]
    pub(crate) fn read(&mut self, n: u32) -> u32 {
        if n == 0 {
            return 0;
        }
        let n = n.min(32);
        let v = self.peek32() & (u32::MAX >> (32 - n));
        self.skip(n);
        v
    }

    /// Counts and reads ones up to `most`, and the zero after them if fewer: the count.
    #[inline(always)]
    pub(crate) fn ones(&mut self, most: u32) -> u32 {
        let run = self.peek32().trailing_ones();
        if run >= most {
            self.skip(most);
            return most;
        }
        self.skip(run + 1);
        run
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_lowest_bits_first() {
        let mut b = Bits::new(&[0b1011_0110, 0xFF, 0x01]);
        assert!(!b.bit());
        assert_eq!(b.read(3), 0b011);
        assert_eq!(b.ones(8), 2);
        assert_eq!(b.ones(4), 4);
        assert_eq!(b.read(12), 0x3F);
        assert!(!b.overran());
        assert_eq!(b.read(10), 0);
        assert!(b.overran());
    }
}
