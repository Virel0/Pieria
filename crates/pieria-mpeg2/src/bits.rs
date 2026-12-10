//! A bit reader for one slice or header, most significant bit first. Each peek loads the eight
//! bytes at the bit position and shifts the field out; past the data's end the load is zeros,
//! so a peek never fails, and [`Bits::overrun`] tells afterwards whether a read went past the
//! end.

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
    /// A reader at the first bit of `data`.
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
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

    /// The next `n` bits, 0 to 32, without moving past them; zeros past the end.
    #[inline]
    pub(crate) fn peek(&self, n: u32) -> u32 {
        let aligned = load(self.data, self.pos / 8) << (self.pos % 8);
        // Two shifts, so that n = 0 needs no shift by 64.
        ((aligned >> 1) >> (63 - (n.min(32) & 63))) as u32
    }

    /// Moves past `n` bits, even past the end (see [`Bits::overrun`]).
    #[inline]
    pub(crate) fn skip(&mut self, n: u32) {
        self.pos = self.pos.saturating_add(n as usize);
    }

    /// Reads `n` bits, 0 to 32.
    #[inline]
    pub(crate) fn read(&mut self, n: u32) -> u32 {
        let v = self.peek(n);
        self.skip(n);
        v
    }

    /// Reads one bit.
    #[inline]
    pub(crate) fn bit(&mut self) -> bool {
        self.read(1) == 1
    }
}

/// A reader for a loop that reads many short codes in a row, such as a block's coefficients:
/// it holds the next bits in a word, reloaded only once fewer than 32 are left, so a code
/// takes a shift to see and a shift to move past. It reads exactly what [`Bits`] would, zeros
/// past the end included, and hands its position back with [`Window::finish`].
#[derive(Debug)]
pub(crate) struct Window<'a> {
    data: &'a [u8],
    pos: usize,
    /// The bits from `pos` on, most significant first.
    word: u64,
    /// How many of `word`'s bits are loaded: at least 32 after [`Window::peek`].
    have: u32,
}

impl<'a> Window<'a> {
    /// A window at `bits`'s position.
    #[inline]
    pub(crate) fn new(bits: &Bits<'a>) -> Self {
        Self {
            data: bits.data,
            pos: bits.pos,
            word: 0,
            have: 0,
        }
    }

    /// The next 32 bits, zeros past the end.
    #[inline(always)]
    pub(crate) fn peek(&mut self) -> u32 {
        if self.have < 32 {
            let shift = (self.pos % 8) as u32;
            self.word = load(self.data, self.pos / 8) << shift;
            self.have = 64 - shift;
        }
        (self.word >> 32) as u32
    }

    /// Moves past `n` bits, at most what the last [`Window::peek`] showed.
    #[inline(always)]
    pub(crate) fn skip(&mut self, n: u32) {
        let n = n.min(32);
        self.word <<= n;
        self.have -= n.min(self.have);
        self.pos = self.pos.saturating_add(n as usize);
    }

    /// Reads `n` bits, 0 to 32.
    #[inline(always)]
    pub(crate) fn read(&mut self, n: u32) -> u32 {
        let v = ((u64::from(self.peek()) << 32) >> 1 >> (63 - (n.min(32) & 63))) as u32;
        self.skip(n);
        v
    }

    /// Puts the position reached back into `bits`.
    #[inline]
    pub(crate) fn finish(self, bits: &mut Bits<'a>) {
        bits.pos = self.pos;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_across_bytes_and_zeros_past_the_end() {
        let mut b = Bits::new(&[0b1010_1100, 0xFF]);
        assert_eq!(b.read(3), 0b101);
        assert_eq!(b.read(7), 0b011_0011);
        assert_eq!(b.peek(10), 0b11_1111_0000);
        assert!(!b.overrun());
        b.skip(10);
        assert!(b.overrun());
        assert_eq!(b.read(32), 0);
    }
}
