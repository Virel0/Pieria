//! Writing the bits of OBU headers and the uncompressed frame header: fixed-width numbers
//! (`f(n)`) and the descriptors of section 4.10, each the exact inverse of its parsing process.

/// Bits written most significant first into bytes, as `f(n)` reads them (8.1).
#[derive(Debug, Default, Clone)]
pub(crate) struct BitWriter {
    bytes: Vec<u8>,
    /// Bits used in the last byte, 0 when it's full or there is none.
    used: u32,
}

impl BitWriter {
    /// An empty writer.
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// `value`'s low `n` bits, most significant first: `f(n)`. `n` is at most 32.
    pub(crate) fn f(&mut self, n: u32, value: u32) {
        for i in (0..n).rev() {
            self.bit((value >> i) & 1 == 1);
        }
    }

    /// One bit.
    pub(crate) fn bit(&mut self, set: bool) {
        if self.used == 0 {
            self.bytes.push(0);
        }
        if set && let Some(last) = self.bytes.last_mut() {
            *last |= 0x80 >> self.used;
        }
        self.used = (self.used + 1) % 8;
    }

    /// A flag as one bit.
    pub(crate) fn flag(&mut self, set: bool) {
        self.bit(set);
    }

    /// `uvlc()` (4.10.3): leading zeros, a one, then the value's low bits. Values up to
    /// 2^32 - 2 round-trip; the parser maps 32 or more leading zeros to 2^32 - 1.
    #[allow(
        dead_code,
        reason = "for the headers of later stages; checked against its parsing process"
    )]
    pub(crate) fn uvlc(&mut self, value: u32) {
        let biased = u64::from(value) + 1;
        let leading = 63 - biased.leading_zeros();
        for _ in 0..leading {
            self.bit(false);
        }
        self.bit(true);
        for i in (0..leading).rev() {
            self.bit((biased >> i) & 1 == 1);
        }
    }

    /// `su(n)` (4.10.6): `value` in `n` bits, two's complement.
    #[allow(
        dead_code,
        reason = "for the headers of later stages; checked against its parsing process"
    )]
    pub(crate) fn su(&mut self, n: u32, value: i32) {
        let mask = if n >= 32 { u32::MAX } else { (1u32 << n) - 1 };
        self.f(n, value.cast_unsigned() & mask);
    }

    /// `ns(n)` (4.10.7): `value` below `n`, the first `(1 << w) - n` values in one bit less.
    #[allow(
        dead_code,
        reason = "for the headers of later stages; checked against its parsing process"
    )]
    pub(crate) fn ns(&mut self, n: u32, value: u32) {
        if n <= 1 {
            return;
        }
        let w = 32 - n.leading_zeros();
        let m = (1u32 << w) - n;
        if value < m {
            self.f(w - 1, value);
        } else {
            let v = value + m;
            self.f(w - 1, v >> 1);
            self.bit(v & 1 == 1);
        }
    }

    /// Zero bits up to the next byte boundary: `byte_alignment()` (5.3.5).
    pub(crate) fn byte_alignment(&mut self) {
        self.used = 0;
    }

    /// `trailing_bits()` (5.3.4): a one, then zeros to the byte boundary.
    pub(crate) fn trailing_bits(&mut self) {
        self.bit(true);
        self.byte_alignment();
    }

    /// Bits written so far.
    #[allow(
        dead_code,
        reason = "for the headers of later stages; checked against its parsing process"
    )]
    pub(crate) fn position(&self) -> usize {
        match self.used {
            0 => self.bytes.len() * 8,
            used => (self.bytes.len() - 1) * 8 + used as usize,
        }
    }

    /// The bytes written, the last padded with zeros.
    pub(crate) fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }
}

/// `leb128()` (4.10.5) of `value`, in as few bytes as it takes.
pub(crate) fn leb128(mut value: u64, out: &mut Vec<u8>) {
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

/// `le(n)` (4.10.4): `value`'s low `n` bytes, least significant first.
#[allow(
    dead_code,
    reason = "for the tile sizes of later stages; checked against its parsing process"
)]
pub(crate) fn le(n: usize, value: u64, out: &mut Vec<u8>) {
    for i in 0..n {
        out.push((value >> (8 * i)) as u8);
    }
}

#[cfg(test)]
mod tests;
