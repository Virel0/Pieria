//! A bit writer for FLAC frames, most significant bit first, built for speed like the reader in
//! `bits`: bits collect in a 64-bit register and go out 32 at a time, so a Rice code is usually
//! one shift, one OR and a compare.

/// Writes bits after the bytes already in its buffer.
#[derive(Debug, Clone, Default)]
pub(crate) struct BitWriter {
    bytes: Vec<u8>,
    /// Bits not yet in `bytes`, in the low `held` bits; anything above them is left over from
    /// earlier and ignored.
    register: u64,
    /// How many bits `register` holds, always under 32 between calls.
    held: u32,
}

impl BitWriter {
    /// Empties the writer, keeping its buffer.
    pub(crate) fn clear(&mut self) {
        self.bytes.clear();
        self.register = 0;
        self.held = 0;
    }

    /// Appends whole bytes; the writer must be at a byte boundary, as after [`BitWriter::clear`]
    /// or [`BitWriter::align`].
    pub(crate) fn bytes_out(&mut self, data: &[u8]) {
        self.align();
        self.bytes.extend_from_slice(data);
    }

    /// The low `n` bits of `value`, `n` from 0 to 32.
    #[inline(always)]
    pub(crate) fn put(&mut self, value: u64, n: u32) {
        if n == 0 {
            return;
        }
        let n = n.min(32);
        let value = value & (u64::MAX >> (64 - n));
        // `held` is under 32, so the register has room for 32 more bits.
        self.register = (self.register << n) | value;
        self.held += n;
        if self.held >= 32 {
            self.held -= 32;
            let word = (self.register >> self.held) as u32;
            self.bytes.extend_from_slice(&word.to_be_bytes());
        }
    }

    /// `value` as an `n`-bit two's complement number, `n` from 0 to 32; the caller knows it fits.
    #[inline(always)]
    pub(crate) fn put_signed(&mut self, value: i64, n: u32) {
        self.put(value as u64, n);
    }

    /// `count` zero bits.
    pub(crate) fn zeros(&mut self, mut count: u64) {
        while count > 32 {
            self.put(0, 32);
            count -= 32;
        }
        self.put(0, count as u32);
    }

    /// A unary number: `count` zeros, then a one.
    pub(crate) fn unary(&mut self, count: u64) {
        self.zeros(count);
        self.put(1, 1);
    }

    /// `residuals` as Rice codes with parameter `k`, 0 to 30, each folded as RFC 9639, 9.2.7.2
    /// says: twice the value, or twice its size less one for a negative one. Every residual
    /// is above −2^31, so its folded value fits 32 bits.
    #[inline(always)]
    pub(crate) fn rice(&mut self, residuals: &[i32], k: u32) {
        let low = (1u32 << k) - 1;
        for &r in residuals {
            let folded = (r.wrapping_shl(1) ^ (r >> 31)) as u32;
            let quotient = folded >> k;
            // The code is `quotient` zeros, a one, then the low k bits: written whole when it
            // fits 32 bits, as it does for all but the rare large residual.
            let code = u64::from((1 << k) | (folded & low));
            if quotient + k < 32 {
                self.put(code, quotient + 1 + k);
            } else {
                self.zeros(u64::from(quotient));
                self.put(code, k + 1);
            }
        }
    }

    /// Zero bits up to the next byte boundary, then everything held into the buffer.
    pub(crate) fn align(&mut self) {
        let partial = self.held % 8;
        if partial != 0 {
            self.put(0, 8 - partial);
        }
        while self.held >= 8 {
            self.held -= 8;
            self.bytes.push((self.register >> self.held) as u8);
        }
    }

    /// Bits written so far.
    #[cfg(test)]
    pub(crate) fn len_bits(&self) -> u64 {
        self.bytes.len() as u64 * 8 + u64::from(self.held)
    }

    /// The bytes written, up to the last whole byte: everything after [`BitWriter::align`].
    pub(crate) fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

#[cfg(test)]
mod tests;
