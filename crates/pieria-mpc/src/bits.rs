// Ported from libmpcdec, Copyright (c) 2005-2009, The Musepack Development Team, under the
// 3-clause BSD licence in this crate's LICENSE-MUSEPACK.
//! A reader of bits, highest first, that reads zeros past the end of its bytes: a frame whose
//! codes run past its end is told by where the reader stopped.

/// How many ways there are to choose k of n things: row k, 0 to 16, column n, 0 to 32.
pub(crate) type Ways = [[u32; 33]; 17];

/// Pascal's triangle, a diagonal to a row: each number is the one before it in its row and the one
/// above that together.
pub(crate) fn ways() -> Ways {
    let mut table = [[0; 33]; 17];
    let mut above = [1; 33];
    for (k, row) in table.iter_mut().enumerate() {
        if k > 0 {
            let mut before = 0;
            for (way, last) in row.iter_mut().skip(1).zip(&above) {
                *way = before + last;
                before = *way;
            }
            above = *row;
        } else {
            *row = above;
        }
    }
    table
}

/// Reads bits from a byte slice.
#[derive(Debug, Clone)]
pub(crate) struct Bits<'a> {
    data: &'a [u8],
    /// The byte the next top-up starts at.
    next: usize,
    /// The next `held` bits, highest first, zeros below them.
    word: u64,
    held: u32,
}

impl<'a> Bits<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            next: 0,
            word: 0,
            held: 0,
        }
    }

    /// How many bits have been taken, those past the end included.
    pub(crate) fn position(&self) -> usize {
        self.next * 8 - self.held as usize
    }

    /// Whether more bits have been taken than there are.
    pub(crate) fn overrun(&self) -> bool {
        self.position() > self.data.len() * 8
    }

    /// Tops the word up to at least 32 bits.
    #[inline(always)]
    fn refill(&mut self) {
        if self.held < 32 {
            let four = match self.data.get(self.next..self.next + 4) {
                Some(&[a, b, c, d]) => u32::from_be_bytes([a, b, c, d]),
                _ => self.last(),
            };
            self.word |= u64::from(four) << (32 - self.held);
            self.held += 32;
            self.next += 4;
        }
    }

    /// The last bytes, zeros after them.
    #[cold]
    fn last(&self) -> u32 {
        let mut four = [0u8; 4];
        let rest = self.data.get(self.next..).unwrap_or_default();
        for (to, from) in four.iter_mut().zip(rest) {
            *to = *from;
        }
        u32::from_be_bytes(four)
    }

    /// The next 16 bits, not taken.
    #[inline(always)]
    pub(crate) fn peek16(&mut self) -> u16 {
        self.refill();
        (self.word >> 48) as u16
    }

    /// Takes `count` bits just looked at, at most 16.
    #[inline(always)]
    pub(crate) fn take(&mut self, count: u32) {
        self.word <<= count & 31;
        self.held = self.held.saturating_sub(count);
    }

    /// Takes `count` bits, at most 32, as a number.
    #[inline(always)]
    pub(crate) fn read(&mut self, count: u32) -> u32 {
        if count == 0 {
            return 0;
        }
        self.refill();
        let value = (self.word >> (64 - count.min(32))) as u32;
        self.word <<= count.min(32);
        self.held -= count.min(32);
        value
    }

    /// A number from 0 to `most`, at most 32, in as few bits as its range allows: the lowest
    /// ones take one bit less where the range isn't a power of two.
    pub(crate) fn up_to(&mut self, most: u32) -> u32 {
        self.truncated(most + 1)
    }

    /// Which of `count` things, at most 32, are the chosen `chosen`, at most 16: a bit each.
    pub(crate) fn choice(&mut self, table: &Ways, chosen: u32, count: u32) -> u32 {
        let ways = |k: u32, n: u32| {
            let row = table.get(k as usize);
            row.and_then(|row| row.get(n as usize))
                .copied()
                .unwrap_or(0)
        };
        // The makers' tables lack the last entry, so half of 32 takes 30 whole bits.
        let mut code = match (chosen, count) {
            (16, 32) => self.read(30),
            _ => self.truncated(ways(chosen, count)),
        };
        let (mut left, mut bits) = (chosen, 0);
        for n in (0..count).rev() {
            if left == 0 {
                break;
            }
            let without = ways(left, n);
            if code >= without {
                bits |= 1 << n;
                code -= without;
                left -= 1;
            }
        }
        bits
    }

    /// A number below `count`: in the bits `count` - 1 takes, or one less for the lowest.
    fn truncated(&mut self, count: u32) -> u32 {
        let len = u32::BITS - count.saturating_sub(1).leading_zeros();
        if len == 0 {
            return 0;
        }
        let short = (1u64 << len) as u32 - count;
        let value = self.read(len - 1);
        if value < short && len > 0 {
            return value;
        }
        (value << 1 | self.read(1)) - short
    }
}

#[cfg(test)]
mod tests;
