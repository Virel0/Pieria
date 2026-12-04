use pieria_core::Error;

/// The longest exp-Golomb prefix H.264 and HEVC allow: 32 zeros, for values up to 2^33 − 2.
const MAX_EXP_GOLOMB_ZEROS: u32 = 32;

/// Reads bits most significant first, as video and audio headers are packed. Reading past the
/// end is an [`Error::Truncated`] at the byte where the data ends; nothing reads outside the
/// slice.
#[derive(Debug, Clone)]
pub struct BitReader<'a> {
    data: &'a [u8],
    /// Bits read so far.
    pos: u64,
}

impl<'a> BitReader<'a> {
    /// A reader at the first bit of `data`.
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    /// How many bits have been read or skipped.
    pub fn position(&self) -> u64 {
        self.pos
    }

    /// How many bits are left.
    pub fn bits_left(&self) -> u64 {
        self.len_bits().saturating_sub(self.pos)
    }

    /// Whether the next bit starts a byte.
    pub fn is_byte_aligned(&self) -> bool {
        self.pos.is_multiple_of(8)
    }

    /// Skips to the start of the next byte, unless already at one.
    pub fn align_to_byte(&mut self) {
        self.pos = self.pos.div_ceil(8).saturating_mul(8).min(self.len_bits());
    }

    /// The next bit.
    pub fn read_bit(&mut self) -> Result<bool, Error> {
        Ok(self.read_bits(1)? == 1)
    }

    /// The next `n` bits as a number, first bit most significant; `n` may be 0 to 64.
    pub fn read_bits(&mut self, n: u32) -> Result<u64, Error> {
        let value = self.peek_bits(n)?;
        self.pos = self.pos.saturating_add(u64::from(n));
        Ok(value)
    }

    /// The next `n` bits as [`BitReader::read_bits`] would give them, without moving past them.
    pub fn peek_bits(&self, n: u32) -> Result<u64, Error> {
        if n > 64 {
            return Err(Error::Invalid {
                at: self.byte_offset(),
                what: "more than 64 bits asked for at once",
            });
        }
        if u64::from(n) > self.bits_left() {
            return Err(self.truncated());
        }
        let mut value = 0u64;
        let mut pos = self.pos;
        let mut remaining = n;
        while remaining > 0 {
            let byte = usize::try_from(pos / 8)
                .ok()
                .and_then(|i| self.data.get(i))
                .copied()
                .ok_or_else(|| self.truncated())?;
            // Bits of this byte not yet read, and how many of them to take.
            let unread = 8 - u32::try_from(pos % 8).unwrap_or(0);
            let take = unread.min(remaining);
            let bits = (u32::from(byte) >> (unread - take)) & ((1u32 << take) - 1);
            value = (value << take) | u64::from(bits);
            pos = pos.saturating_add(u64::from(take));
            remaining -= take;
        }
        Ok(value)
    }

    /// Skips `n` bits.
    pub fn skip_bits(&mut self, n: u64) -> Result<(), Error> {
        if n > self.bits_left() {
            return Err(self.truncated());
        }
        self.pos = self.pos.saturating_add(n);
        Ok(())
    }

    /// An unsigned exp-Golomb code, `ue(v)` in H.264 and HEVC: as many zeros as the value has
    /// bits after its leading one, then the value plus one.
    pub fn read_ue(&mut self) -> Result<u64, Error> {
        let start = self.byte_offset();
        let mut zeros = 0;
        while !self.read_bit()? {
            zeros += 1;
            if zeros > MAX_EXP_GOLOMB_ZEROS {
                return Err(Error::Invalid {
                    at: start,
                    what: "an exp-Golomb code longer than 32 bits",
                });
            }
        }
        // At most 32 zeros, so neither the prefix's value nor the suffix overflows.
        let suffix = self.read_bits(zeros)?;
        Ok(((1u64 << zeros) - 1) + suffix)
    }

    /// A signed exp-Golomb code, `se(v)`: 1, −1, 2, −2… in the order of the unsigned codes
    /// after zero.
    pub fn read_se(&mut self) -> Result<i64, Error> {
        let k = i64::try_from(self.read_ue()?).map_err(|_| Error::Invalid {
            at: self.byte_offset(),
            what: "an exp-Golomb code too large for a signed value",
        })?;
        Ok(if k % 2 == 1 { k / 2 + 1 } else { -(k / 2) })
    }

    fn len_bits(&self) -> u64 {
        u64::try_from(self.data.len())
            .unwrap_or(u64::MAX)
            .saturating_mul(8)
    }

    fn byte_offset(&self) -> u64 {
        self.pos / 8
    }

    fn truncated(&self) -> Error {
        Error::Truncated {
            at: u64::try_from(self.data.len()).unwrap_or(u64::MAX),
        }
    }
}

#[cfg(test)]
mod tests;
