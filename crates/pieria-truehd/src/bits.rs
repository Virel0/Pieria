//! A bit reader for the coded samples of TrueHD blocks, built for speed: the next bits sit in a
//! 64-bit word, topped up eight bytes at a time, so a Huffman code and the bits after it come
//! from a register and only a top-up touches memory. `pieria_bits::BitReader` reads the headers,
//! a field at a time.

use pieria_core::Error;

/// How many bits the word holds after a top-up, at least.
const HELD: u32 = 57;

/// Reads `data` most significant bit first, from a bit position.
#[derive(Debug, Clone)]
pub(crate) struct Bits<'a> {
    data: &'a [u8],
    /// The byte the next top-up starts at; past the data's end, zeros are loaded.
    next: usize,
    /// The next `held` bits, highest first. Bits below them are either zero or the data's next
    /// bits, so loading them again changes nothing.
    cache: u64,
    /// How many bits of `cache` are loaded and not yet read.
    held: u32,
    /// How many bits of the data are left from the position.
    left: u64,
    /// `data`'s length in bits.
    len: u64,
}

impl<'a> Bits<'a> {
    /// A reader at bit `pos` of `data`.
    pub(crate) fn new(data: &'a [u8], pos: u64) -> Self {
        let len = u64::try_from(data.len())
            .unwrap_or(u64::MAX)
            .saturating_mul(8);
        let mut bits = Self {
            data,
            next: usize::try_from(pos / 8).unwrap_or(usize::MAX),
            cache: 0,
            held: 0,
            left: len.saturating_sub(pos / 8 * 8),
            len,
        };
        bits.refill();
        // Dropping the first bits of a byte: at most 7, which the word holds.
        let skip = (pos % 8) as u32;
        bits.cache <<= skip;
        bits.held -= skip;
        bits.left = bits.left.saturating_sub(u64::from(skip));
        bits
    }

    /// The bit position.
    pub(crate) fn position(&self) -> u64 {
        self.len.saturating_sub(self.left)
    }

    /// Tops the word up to at least [`HELD`] bits, a whole byte at a time.
    #[inline(always)]
    fn refill(&mut self) {
        if self.held >= HELD {
            return;
        }
        let word = match self
            .data
            .get(self.next..)
            .and_then(|d| d.first_chunk::<8>())
        {
            Some(chunk) => u64::from_be_bytes(*chunk),
            None => {
                let mut chunk = [0u8; 8];
                let rest = self.data.get(self.next..).unwrap_or_default();
                for (to, from) in chunk.iter_mut().zip(rest) {
                    *to = *from;
                }
                u64::from_be_bytes(chunk)
            }
        };
        // `held` is below 57, so the shift is too, and whole bytes up to 63 bits fit.
        self.cache |= word >> self.held;
        let bytes = (63 - self.held) / 8;
        self.next = self.next.saturating_add(bytes as usize);
        self.held += bytes * 8;
    }

    /// The next 57 bits or more at the top of a word, zeros past the data's end, without moving
    /// past them.
    #[inline(always)]
    pub(crate) fn window(&mut self) -> u64 {
        self.refill();
        self.cache
    }

    /// Moves past `n` bits, at most 57 and no more than [`Bits::window`] just gave, which must be
    /// in the data.
    #[inline(always)]
    pub(crate) fn consume(&mut self, n: u32) -> Result<(), Error> {
        if u64::from(n) > self.left {
            return Err(Error::Truncated { at: self.len / 8 });
        }
        self.left -= u64::from(n);
        let n = n.min(self.held);
        self.cache = self.cache.checked_shl(n).unwrap_or(0);
        self.held -= n;
        Ok(())
    }

    /// The next bit.
    #[inline(always)]
    pub(crate) fn bit(&mut self) -> Result<u32, Error> {
        let bit = (self.window() >> 63) as u32;
        self.consume(1)?;
        Ok(bit)
    }
}

#[cfg(test)]
mod tests;
