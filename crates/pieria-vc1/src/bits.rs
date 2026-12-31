//! A bit reader for one picture or slice, most significant bit first. Each peek loads the eight
//! bytes at the bit position and shifts the field out; past the data's end the load is zeros,
//! so a read never fails, and [`Bits::overrun`] tells afterwards whether one went past the end.

/// The eight bytes of `data` from byte `at`, zeros past the end.
#[inline]
fn load(data: &[u8], at: usize) -> u64 {
    if let Some(bytes) = data.get(at..).and_then(<[u8]>::first_chunk::<8>) {
        return u64::from_be_bytes(*bytes);
    }
    let tail = data.get(at..).unwrap_or_default();
    tail.iter()
        .take(8)
        .enumerate()
        .fold(0, |word, (i, &b)| word | u64::from(b) << (56 - 8 * i))
}

/// Reads data most significant bit first.
#[derive(Debug, Clone)]
pub(crate) struct Bits<'a> {
    data: &'a [u8],
    /// Bits read so far.
    pos: usize,
    /// The data's length in bits.
    len: usize,
}

impl<'a> Bits<'a> {
    /// A reader at bit `pos` of `data`.
    pub(crate) fn new(data: &'a [u8], pos: usize) -> Self {
        Self {
            data,
            pos,
            len: data.len().saturating_mul(8),
        }
    }

    /// How many bits have been read.
    #[cfg(test)]
    pub(crate) fn position(&self) -> usize {
        self.pos
    }

    /// Whether reads went past the data's end.
    pub(crate) fn overrun(&self) -> bool {
        self.pos > self.len
    }

    /// The next 32 bits, without moving past them; zeros past the end.
    #[inline(always)]
    pub(crate) fn peek32(&self) -> u32 {
        ((load(self.data, self.pos >> 3) << (self.pos & 7)) >> 32) as u32
    }

    /// The next `n` bits, 1 to 32, without moving past them.
    #[inline(always)]
    pub(crate) fn peek(&self, n: u32) -> u32 {
        self.peek32() >> (32 - n.clamp(1, 32))
    }

    /// Moves past `n` bits, even past the end (see [`Bits::overrun`]).
    #[inline(always)]
    pub(crate) fn skip(&mut self, n: u32) {
        self.pos = self.pos.saturating_add(n as usize);
    }

    /// Reads `n` bits, 0 to 32.
    #[inline(always)]
    pub(crate) fn read(&mut self, n: u32) -> u32 {
        if n == 0 {
            return 0;
        }
        let v = self.peek(n);
        self.skip(n);
        v
    }

    /// Reads one bit.
    #[inline(always)]
    pub(crate) fn bit(&mut self) -> bool {
        self.read(1) == 1
    }

    /// Moves to the next byte boundary, if not at one.
    pub(crate) fn align(&mut self) {
        self.pos = self.pos.saturating_add(7) & !7;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_across_bytes_and_zeros_past_the_end() {
        let mut b = Bits::new(&[0b1010_1100, 0xFF], 0);
        assert_eq!(b.read(3), 0b101);
        assert_eq!(b.read(7), 0b011_0011);
        assert_eq!(b.peek(10), 0b11_1111_0000);
        assert!(!b.overrun());
        b.skip(10);
        assert!(b.overrun());
        assert_eq!(b.read(32), 0);
        assert_eq!(b.read(0), 0);
    }

    #[test]
    fn aligns_to_a_byte() {
        let mut b = Bits::new(&[0xFF, 0x80], 3);
        b.align();
        assert_eq!(b.position(), 8);
        b.align();
        assert_eq!(b.position(), 8);
        assert!(b.bit());
    }
}
