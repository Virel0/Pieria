//! A bit reader for one AC-3 sync frame, built for the mantissas, which are most of a frame's
//! reads. Each read loads the eight bytes at the bit position and shifts the field out, so no
//! read waits on the one before but for the position, and none branches on how many bits are
//! held. The decoder copies each frame into a buffer with zero bytes after it, so a load never
//! runs short; the frame's own length still bounds every read.

use pieria_core::Error;

/// Zero bytes kept after a frame in the decoder's copy, so eight-byte loads never run short.
pub(crate) const PADDING: usize = 8;

/// Reads a frame most significant bit first.
#[derive(Debug, Clone)]
pub(crate) struct Bits<'a> {
    /// The frame followed by [`PADDING`] zero bytes.
    data: &'a [u8],
    /// Bits read so far.
    pos: usize,
    /// The frame's length in bits, without the padding.
    len: usize,
}

impl<'a> Bits<'a> {
    /// A reader at the first bit of `data`, which is a frame of `len` bytes and its padding.
    pub(crate) fn new(data: &'a [u8], len: usize) -> Self {
        Self {
            data,
            pos: 0,
            len: len.min(data.len().saturating_sub(PADDING)) * 8,
        }
    }

    /// How many bits have been read.
    pub(crate) fn position(&self) -> usize {
        self.pos
    }

    /// How many bits are left in the frame.
    pub(crate) fn left(&self) -> usize {
        self.len - self.pos.min(self.len)
    }

    /// The next `n` bits as a number; `n` is 0 to 16.
    #[inline]
    pub(crate) fn read(&mut self, n: u32) -> Result<u32, Error> {
        if n > 16 || self.pos + n as usize > self.len {
            return Err(self.truncated());
        }
        Ok(self.read_unchecked(n))
    }

    /// The next `n` bits, 0 to 16, where the caller has made sure the frame holds them: past
    /// its end they would come from the padding, or be zero, never from outside the buffer.
    #[inline(always)]
    pub(crate) fn read_unchecked(&mut self, n: u32) -> u32 {
        let word = self
            .data
            .get(self.pos / 8..)
            .and_then(<[u8]>::first_chunk::<8>)
            .map_or(0, |b| u64::from_be_bytes(*b));
        let aligned = word << (self.pos % 8);
        self.pos += n as usize;
        // Two shifts, so that n = 0 needs no shift by 64.
        ((aligned >> 1) >> (63 - (n & 31))) as u32
    }

    /// The next bit.
    #[inline]
    pub(crate) fn flag(&mut self) -> Result<bool, Error> {
        Ok(self.read(1)? == 1)
    }

    /// The next `n` bits, at most 8, as a byte.
    #[inline]
    pub(crate) fn byte(&mut self, n: u32) -> Result<u8, Error> {
        Ok((self.read(n.min(8))? & 0xff) as u8)
    }

    /// Skips `n` bits.
    pub(crate) fn skip(&mut self, n: usize) -> Result<(), Error> {
        let to = self.pos.saturating_add(n);
        if to > self.len {
            return Err(self.truncated());
        }
        self.pos = to;
        Ok(())
    }

    /// The byte the reader is in, for an error's place.
    pub(crate) fn at(&self) -> u64 {
        (self.pos / 8) as u64
    }

    fn truncated(&self) -> Error {
        Error::Truncated { at: self.at() }
    }
}

#[cfg(test)]
mod tests;
