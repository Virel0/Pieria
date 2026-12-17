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
