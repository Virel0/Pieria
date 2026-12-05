//! Reading a deflate stream's bits: packed from each byte's least significant bit up (RFC 1951,
//! section 3.1.1), loaded eight bytes at a time where the data allows.

use pieria_core::Error;

use crate::as_u64;

/// Bits read least significant first, with up to 63 of them held ahead.
pub(crate) struct Bits<'a> {
    data: &'a [u8],
    /// The next byte to load.
    pos: usize,
    /// Loaded bits, the next one lowest. Bits above `count` may hold the low bits of the byte at
    /// `pos`, which the next load ORs in again unchanged.
    buf: u64,
    /// How many of `buf`'s bits are loaded.
    count: u32,
}

impl<'a> Bits<'a> {
    /// A reader at byte `pos` of `data`.
    pub(crate) fn new(data: &'a [u8], pos: usize) -> Self {
        Self {
            data,
            pos,
            buf: 0,
            count: 0,
        }
    }

    /// Loads bytes until at least 56 bits are held, or the data ends.
    #[inline]
    pub(crate) fn refill(&mut self) {
        if let Some(word) = self
            .data
            .get(self.pos..)
            .and_then(|rest| rest.first_chunk::<8>())
        {
            self.buf |= u64::from_le_bytes(*word) << self.count;
            // Whole bytes that fit: count goes to 56..=63, as count | 56 says.
            self.pos += ((63 - self.count) >> 3) as usize;
            self.count |= 56;
            return;
        }
        while self.count <= 56 {
            let Some(&b) = self.data.get(self.pos) else {
                break;
            };
            self.buf |= u64::from(b) << self.count;
            self.pos += 1;
            self.count += 8;
        }
    }

    /// The next 32 bits held, without using them; those past `count` are not data yet.
    #[inline]
    pub(crate) fn peek(&self) -> u32 {
        self.buf as u32
    }

    /// How many bits are held.
    #[inline]
    pub(crate) fn held(&self) -> u32 {
        self.count
    }

    /// Uses `n` held bits; an error if fewer are held, which [`refill`](Self::refill) having
    /// run means the data ended.
    #[inline]
    pub(crate) fn consume(&mut self, n: u32) -> Result<(), Error> {
        if n > self.count {
            return Err(self.ended());
        }
        self.buf >>= n;
        self.count -= n;
        Ok(())
    }

    /// The next `n` bits (at most 16) as a number, the first bit least significant.
    #[inline]
    pub(crate) fn take(&mut self, n: u32) -> Result<u32, Error> {
        if self.count < n {
            self.refill();
        }
        let value = self.peek() & ((1u32 << n) - 1);
        self.consume(n)?;
        Ok(value)
    }

    /// The `n` bytes after the current one ends, as stored blocks and the zlib checksum lie:
    /// the bits left in the current byte are skipped.
    pub(crate) fn bytes(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let start = self.pos - (self.count / 8) as usize;
        self.buf = 0;
        self.count = 0;
        let end = start.checked_add(n).ok_or(self.ended())?;
        let out = self.data.get(start..end).ok_or(self.ended())?;
        self.pos = end;
        Ok(out)
    }

    /// The error for data that ends too soon.
    pub(crate) fn ended(&self) -> Error {
        Error::Truncated {
            at: as_u64(self.data.len()),
        }
    }

    /// The byte the next whole byte starts at, for errors.
    pub(crate) fn at(&self) -> u64 {
        as_u64(self.pos - (self.count / 8) as usize)
    }
}
