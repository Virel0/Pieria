//! Reading a Vorbis packet's bits (Vorbis I, 2): each byte's least significant bit first, a value
//! of several bits taking its least significant bit first. Reading past the packet's end is the
//! end-of-packet condition, which the caller handles as the specification says for where it
//! happens.

/// A packet's bits, read in order.
pub(crate) struct Bits<'a> {
    data: &'a [u8],
    /// The next byte not yet in `held`.
    next: usize,
    /// Bits read ahead, the next one lowest.
    held: u64,
    /// How many bits `held` holds.
    count: u32,
}

impl<'a> Bits<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            next: 0,
            held: 0,
            count: 0,
        }
    }

    /// Tops `held` up from the packet.
    #[inline]
    fn refill(&mut self) {
        if let Some(word) = self.data.get(self.next..self.next + 8) {
            // Eight bytes at once while the packet has them.
            let mut b = [0u8; 8];
            b.copy_from_slice(word);
            let take = (63 - self.count) / 8;
            let mask = if take >= 8 {
                u64::MAX
            } else {
                (1u64 << (take * 8)) - 1
            };
            self.held |= (u64::from_le_bytes(b) & mask) << self.count;
            self.count += take * 8;
            self.next += take as usize;
            return;
        }
        while self.count <= 56 {
            let Some(&byte) = self.data.get(self.next) else {
                return;
            };
            self.held |= u64::from(byte) << self.count;
            self.count += 8;
            self.next += 1;
        }
    }

    /// The next `n` bits (at most 32) as a number, or `None` at the end of the packet.
    #[inline]
    pub(crate) fn read(&mut self, n: u32) -> Option<u32> {
        if self.count < n {
            self.refill();
            if self.count < n {
                self.count = 0;
                self.held = 0;
                self.next = self.data.len();
                return None;
            }
        }
        let value = (self.held & ((1u64 << n) - 1)) as u32;
        self.held >>= n;
        self.count -= n;
        Some(value)
    }

    /// Whether the next bit is set, or `None` at the end of the packet.
    #[inline]
    pub(crate) fn flag(&mut self) -> Option<bool> {
        self.read(1).map(|b| b == 1)
    }

    /// The next `n` bits (at most 32) without taking them, with zeros past the packet's end, and
    /// how many of them the packet holds.
    #[inline]
    pub(crate) fn peek(&mut self, n: u32) -> (u32, u32) {
        if self.count < n {
            self.refill();
        }
        ((self.held & ((1u64 << n) - 1)) as u32, self.count.min(n))
    }

    /// Takes `n` bits that [`Bits::peek`] showed were there.
    #[inline]
    pub(crate) fn skip(&mut self, n: u32) {
        let n = n.min(self.count);
        self.held >>= n;
        self.count -= n;
    }

    /// How many bits are left in the packet.
    pub(crate) fn left(&self) -> u64 {
        (self.data.len() - self.next) as u64 * 8 + u64::from(self.count)
    }
}

/// The bits needed to hold `value`: 0 for 0, 1 for 1, 2 for 2 and 3, and so on (Vorbis I, 9.2.1).
pub(crate) fn ilog(value: u32) -> u32 {
    32 - value.leading_zeros()
}

#[cfg(test)]
mod tests;
