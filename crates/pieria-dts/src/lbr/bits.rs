//! LBR's bit reader: fields are read least significant bit first, from each byte's lowest bit up
//! (`docs/observations/dts-lbr.md`), and the index-hopping codes of tables 9-58 to 9-60.

use pieria_core::Error;

/// Reads bits from a chunk's data.
pub(super) struct Lsb<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Lsb<'a> {
    /// A reader at the start of `data`.
    pub(super) fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }

    /// The next bit.
    pub(super) fn bit(&mut self) -> Result<u32, Error> {
        let byte = self.data.get(self.at >> 3).ok_or(Error::Truncated {
            at: self.data.len() as u64,
        })?;
        let bit = (byte >> (self.at & 7)) & 1;
        self.at += 1;
        Ok(u32::from(bit))
    }

    /// The next `n` bits, `n` at most 32, the first read as the lowest.
    pub(super) fn bits(&mut self, n: u32) -> Result<u32, Error> {
        let mut value = 0;
        for i in 0..n.min(32) {
            value |= self.bit()? << i;
        }
        Ok(value)
    }

    /// The next 8 bits, the first read as the lowest, without moving on; 0 for those past the
    /// data.
    pub(super) fn peek_byte(&self) -> u8 {
        let i = self.at >> 3;
        let byte = |i: usize| self.data.get(i).copied().unwrap_or(0);
        (u16::from_le_bytes([byte(i), byte(i + 1)]) >> (self.at & 7)) as u8
    }

    /// Moves `n` bits on.
    pub(super) fn advance(&mut self, n: usize) {
        self.at += n;
    }

    /// A value coded with one of the index-hopping tables: from row 1, a row whose A is 0xFF is
    /// a leaf of value B − 1, and at any other row a 0 bit goes A rows on and a 1 bit B rows on.
    /// A leaf with B = 0 is an escape: 3 bits give n, and the value is in the next n + 1 bits
    /// (table 9-18 prints n + 4; the measurement settles n + 1).
    pub(super) fn code(&mut self, table: &[(u8, u8)]) -> Result<u32, Error> {
        let mut row = 1usize;
        loop {
            let &(a, b) = table.get(row).ok_or(Error::Invalid {
                at: 0,
                what: "a DTS LBR code past its table",
            })?;
            if a == 0xFF {
                return if b == 0 {
                    self.escape()
                } else {
                    Ok(u32::from(b) - 1)
                };
            }
            row += usize::from(if self.bit()? == 1 { b } else { a });
        }
    }

    /// An escaped value: 3 bits give n, then n + 1 bits the value.
    pub(super) fn escape(&mut self) -> Result<u32, Error> {
        let n = self.bits(3)?;
        self.bits(n + 1)
    }
}

/// Reads a chunk's bits as ffmpeg's decoder reads grid 1 (`docs/observations/dts-lbr.md`): a
/// code takes its bits from where the reader stands, the bytes after the chunk included, but the
/// reader never moves more than 8 bits past the chunk's end, so that past it every read starts
/// at the same place.
pub(super) struct Clamped<'a> {
    /// The chunk's data and whatever follows it.
    data: &'a [u8],
    /// The chunk's length in bits.
    end: usize,
    at: usize,
}

impl<'a> Clamped<'a> {
    /// A reader at the start of a chunk of `len` bytes, the first of `data`.
    pub(super) fn new(data: &'a [u8], len: usize) -> Self {
        Self {
            data,
            end: 8 * len,
            at: 0,
        }
    }

    /// The bits left before the chunk's end.
    pub(super) fn left(&self) -> usize {
        self.end.saturating_sub(self.at)
    }

    /// Whether the reader has moved past the chunk's end.
    pub(super) fn overran(&self) -> bool {
        self.at > self.end
    }

    /// The bit at `pos`, 0 past the data.
    fn bit_at(&self, pos: usize) -> u32 {
        self.data
            .get(pos >> 3)
            .map_or(0, |b| u32::from((b >> (pos & 7)) & 1))
    }

    /// Moves `n` bits on, no further than 8 bits past the chunk's end.
    fn skip(&mut self, n: usize) {
        self.at = (self.at + n).min(self.end + 8);
    }

    /// The next `n` bits, `n` at most 32, the first read as the lowest.
    pub(super) fn bits(&mut self, n: u32) -> u32 {
        let value = (0..n.min(32)).fold(0, |v, i| v | self.bit_at(self.at + i as usize) << i);
        self.skip(n as usize);
        value
    }

    /// A value coded with one of the index-hopping tables, as [`Lsb::code`] reads it, its code's
    /// bits taken from where the reader stands.
    pub(super) fn code(&mut self, table: &[(u8, u8)]) -> Result<u32, Error> {
        let mut row = 1usize;
        let mut pos = self.at;
        loop {
            let &(a, b) = table.get(row).ok_or(Error::Invalid {
                at: 0,
                what: "a DTS LBR code past its table",
            })?;
            if a == 0xFF {
                self.skip(pos - self.at);
                return Ok(if b == 0 {
                    let n = self.bits(3);
                    self.bits(n + 1)
                } else {
                    u32::from(b) - 1
                });
            }
            row += usize::from(if self.bit_at(pos) == 1 { b } else { a });
            pos += 1;
        }
    }
}
