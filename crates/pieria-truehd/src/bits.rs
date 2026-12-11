//! A bit reader for the coded samples of TrueHD blocks, built for speed: each read loads the
//! eight bytes around the position, so a Huffman code and the bits after it come from one load.
//! `pieria_bits::BitReader` reads the headers, a field at a time.

use pieria_core::Error;

/// Reads `data` most significant bit first, from a bit position.
#[derive(Debug, Clone)]
pub(crate) struct Bits<'a> {
    data: &'a [u8],
    /// Bits read so far, from the start of `data`.
    pos: u64,
    /// `data`'s length in bits.
    len: u64,
}

impl<'a> Bits<'a> {
    /// A reader at bit `pos` of `data`.
    pub(crate) fn new(data: &'a [u8], pos: u64) -> Self {
        let len = u64::try_from(data.len())
            .unwrap_or(u64::MAX)
            .saturating_mul(8);
        Self { data, pos, len }
    }

    /// The bit position.
    pub(crate) fn position(&self) -> u64 {
        self.pos
    }

    /// The next 57 bits or more at the top of a word, zeros past the data's end, without moving
    /// past them.
    #[inline(always)]
    pub(crate) fn window(&self) -> u64 {
        let byte = usize::try_from(self.pos / 8).unwrap_or(usize::MAX);
        let word = match self.data.get(byte..).and_then(|d| d.first_chunk::<8>()) {
            Some(chunk) => u64::from_be_bytes(*chunk),
            None => {
                let mut chunk = [0u8; 8];
                let rest = self.data.get(byte..).unwrap_or_default();
                for (to, from) in chunk.iter_mut().zip(rest) {
                    *to = *from;
                }
                u64::from_be_bytes(chunk)
            }
        };
        word << (self.pos % 8)
    }

    /// Moves past `n` bits, which must be in the data.
    #[inline(always)]
    pub(crate) fn consume(&mut self, n: u32) -> Result<(), Error> {
        let pos = self.pos + u64::from(n);
        if pos > self.len {
            return Err(Error::Truncated { at: self.len / 8 });
        }
        self.pos = pos;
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
