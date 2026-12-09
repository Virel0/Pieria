//! A bit reader for one AAC frame, most significant bit first. Each read loads the eight bytes
//! at the bit position and shifts the field out; past the frame's end the load is zeros, and
//! the frame's length bounds every read. A [`Window`] reads runs of codewords from a register
//! instead, under the same rules.

use pieria_core::Error;

/// The eight bytes of `data` from byte `at`, zeros past the end.
#[inline]
fn load(data: &[u8], at: usize) -> u64 {
    if let Some(bytes) = data.get(at..).and_then(<[u8]>::first_chunk::<8>) {
        return u64::from_be_bytes(*bytes);
    }
    // The frame's last bytes, shifted in one at a time: a copy of a length known only at run
    // time became a call to the C library's `memcpy` for at most seven bytes, and SBR's data,
    // at a frame's end, is read from here often.
    let tail = data.get(at..).unwrap_or_default();
    tail.iter()
        .take(8)
        .enumerate()
        .fold(0, |word, (i, &b)| word | u64::from(b) << (56 - 8 * i))
}

/// Reads a frame most significant bit first.
#[derive(Debug, Clone)]
pub(crate) struct Bits<'a> {
    data: &'a [u8],
    /// Bits read so far.
    pos: usize,
    /// The frame's length in bits.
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

    /// How many bits are left.
    pub(crate) fn left(&self) -> usize {
        self.len.saturating_sub(self.pos)
    }

    /// The eight bytes from byte `at`, zeros past the end.
    #[inline]
    fn load(&self, at: usize) -> u64 {
        load(self.data, at)
    }

    /// The next `n` bits, 0 to 32, without moving past them; zeros past the frame's end.
    #[inline]
    pub(crate) fn peek(&self, n: u32) -> u32 {
        let aligned = self.load(self.pos / 8) << (self.pos % 8);
        // Two shifts, so that n = 0 needs no shift by 64.
        ((aligned >> 1) >> (63 - (n.min(32) & 63))) as u32
    }

    /// Moves past `n` bits.
    #[inline]
    pub(crate) fn skip(&mut self, n: usize) -> Result<(), Error> {
        if self.pos.saturating_add(n) > self.len {
            return Err(self.truncated());
        }
        self.pos += n;
        Ok(())
    }

    /// Reads `n` bits, 0 to 32.
    #[inline]
    pub(crate) fn read(&mut self, n: u32) -> Result<u32, Error> {
        let v = self.peek(n);
        self.skip(n as usize)?;
        Ok(v)
    }

    /// Reads one bit.
    #[inline]
    pub(crate) fn bit(&mut self) -> Result<bool, Error> {
        Ok(self.read(1)? == 1)
    }

    /// Reads `out.len()` bytes, from any bit position.
    pub(crate) fn copy(&mut self, out: &mut [u8]) -> Result<(), Error> {
        if self.left() < out.len().saturating_mul(8) {
            return Err(self.truncated());
        }
        for b in out {
            *b = self.read(8)? as u8;
        }
        Ok(())
    }

    /// Moves to the next byte boundary of the frame.
    pub(crate) fn align(&mut self) -> Result<(), Error> {
        self.skip((8 - self.pos % 8) % 8)
    }

    /// A [`Window`] at the current position, for a run of short reads.
    #[inline]
    pub(crate) fn window(&self) -> Window<'a> {
        let byte = self.pos / 8;
        Window {
            data: self.data,
            cache: self.load(byte),
            byte,
            offset: (self.pos % 8) as u32,
            len: self.len,
        }
    }

    /// Moves to where `window` got to.
    #[inline]
    pub(crate) fn resume(&mut self, window: &Window<'a>) {
        self.pos = window.pos();
    }

    /// The error for a frame that ended inside a field.
    pub(crate) fn truncated(&self) -> Error {
        Error::Truncated {
            at: (self.len / 8) as u64,
        }
    }

    /// The error for a rule broken at the current position.
    pub(crate) fn invalid(&self, what: &'static str) -> Error {
        Error::Invalid {
            at: (self.pos / 8) as u64,
            what,
        }
    }

    /// The error for something valid that isn't decoded.
    pub(crate) fn unsupported(&self, what: &'static str) -> Error {
        Error::Unsupported {
            at: (self.pos / 8) as u64,
            what,
        }
    }
}

/// The bits of a frame from a byte on, kept in a register between reads, for runs of codewords:
/// a read takes them from the register, where [`Bits`] loads them from the frame each time, and
/// the next eight bytes are loaded only once more than 32 bits of the register are used. It
/// reads and checks as [`Bits`] does: zeros past the frame's end, and no read past it.
#[derive(Debug, Clone)]
pub(crate) struct Window<'a> {
    data: &'a [u8],
    /// The eight bytes from `byte`, zeros past the end.
    cache: u64,
    byte: usize,
    /// Bits of `cache` used, at most 32.
    offset: u32,
    /// The frame's length in bits.
    len: usize,
}

impl Window<'_> {
    /// Bits read so far.
    #[inline]
    fn pos(&self) -> usize {
        self.byte * 8 + self.offset as usize
    }

    /// The next 32 bits, without moving past them.
    #[inline]
    pub(crate) fn peek32(&self) -> u32 {
        ((self.cache << self.offset) >> 32) as u32
    }

    /// Moves past `n` bits, at most 32.
    #[inline]
    pub(crate) fn skip(&mut self, n: u32) -> Result<(), Error> {
        if self.pos().saturating_add(n as usize) > self.len {
            return Err(Error::Truncated {
                at: (self.len / 8) as u64,
            });
        }
        self.offset += n;
        if self.offset > 32 {
            self.byte += (self.offset / 8) as usize;
            self.offset %= 8;
            self.cache = load(self.data, self.byte);
        }
        Ok(())
    }
}
