//! A bit writer for the crafted streams' headers and PCM samples.

/// Bits written most significant first.
#[derive(Debug, Clone, Default)]
pub(crate) struct Writer {
    pub(crate) bytes: Vec<u8>,
    /// How many bits of the last byte are written, 0 when it is whole.
    used: u32,
}

impl Writer {
    /// Writes the low `n` bits of `value`.
    pub(crate) fn put(&mut self, value: u64, n: u32) {
        for i in (0..n).rev() {
            if self.used == 0 {
                self.bytes.push(0);
            }
            let bit = (value >> i & 1) as u8;
            *self.bytes.last_mut().unwrap() |= bit << (7 - self.used);
            self.used = (self.used + 1) % 8;
        }
    }

    /// Writes a flag.
    pub(crate) fn flag(&mut self, on: bool) {
        self.put(u64::from(on), 1);
    }

    /// Writes `value` as ue(v).
    pub(crate) fn ue(&mut self, value: u64) {
        let bits = 64 - (value + 1).leading_zeros();
        self.put(0, bits - 1);
        self.put(value + 1, bits);
    }

    /// Writes `value` as se(v).
    pub(crate) fn se(&mut self, value: i64) {
        let code = if value > 0 { 2 * value - 1 } else { -2 * value };
        self.ue(code as u64);
    }

    /// Whether the next bit starts a byte.
    pub(crate) fn aligned(&self) -> bool {
        self.used == 0
    }

    /// Writes zero bits up to the next whole byte.
    pub(crate) fn align(&mut self) {
        self.used = 0;
    }

    /// Writes a one bit, then zero bits up to the next whole byte: `rbsp_trailing_bits( )`
    /// and `byte_alignment( )`.
    pub(crate) fn trailing(&mut self) {
        self.put(1, 1);
        self.align();
    }
}
