//! A bit writer for ALAC frames, most significant bit first: bits collect in a 64-bit register
//! and go out 32 at a time, so most codes are one shift, one OR and a compare.

/// Writes bits after the bytes already in its buffer.
#[derive(Debug, Clone, Default)]
pub(crate) struct BitWriter {
    bytes: Vec<u8>,
    /// Bits not yet in `bytes`, in the low `held` bits; anything above them is left over and
    /// ignored.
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

    /// The low `n` bits of `value`, `n` from 0 to 32.
    #[inline(always)]
    pub(crate) fn put(&mut self, value: u32, n: u32) {
        if n == 0 {
            return;
        }
        let n = n.min(32);
        let value = u64::from(value) & (u64::MAX >> (64 - n));
        // `held` is under 32, so the register has room for 32 more bits.
        self.register = (self.register << n) | value;
        self.held += n;
        if self.held >= 32 {
            self.held -= 32;
            let word = (self.register >> self.held) as u32;
            self.bytes.extend_from_slice(&word.to_be_bytes());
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
    pub(crate) fn len_bits(&self) -> u64 {
        self.bytes.len() as u64 * 8 + u64::from(self.held)
    }

    /// Cuts what was written back to `bits` bits, a length [`BitWriter::len_bits`] gave
    /// earlier.
    pub(crate) fn truncate(&mut self, bits: u64) {
        let written = self.len_bits();
        if bits >= written {
            return;
        }
        let in_bytes = self.bytes.len() as u64 * 8;
        if bits >= in_bytes {
            // Only bits in the register go.
            let drop = (written - bits) as u32;
            self.register >>= drop;
            self.held -= drop;
            return;
        }
        let keep = (bits / 8) as usize;
        let partial = (bits % 8) as u32;
        let tail = if partial > 0 {
            self.bytes
                .get(keep)
                .map_or(0, |&b| u32::from(b) >> (8 - partial))
        } else {
            0
        };
        self.bytes.truncate(keep);
        self.register = u64::from(tail);
        self.held = partial;
    }

    /// The bytes written, up to the last whole byte: everything after [`BitWriter::align`].
    pub(crate) fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

#[cfg(test)]
mod tests {
    use crate::bits::Bits;

    use super::*;

    #[test]
    fn writes_what_the_reader_reads() {
        let mut w = BitWriter::default();
        let fields: [(u32, u32); 7] = [
            (0b101, 3),
            (0x1234_5678, 32),
            (0, 0),
            (1, 1),
            (0x7FFF, 15),
            (0xFFFF_FFFF, 32),
            (0b10, 2),
        ];
        for (v, n) in fields {
            w.put(v, n);
        }
        assert_eq!(w.len_bits(), 85);
        w.align();
        assert_eq!(w.bytes().len(), 11);
        let mut r = Bits::new(w.bytes());
        for (v, n) in fields {
            assert_eq!(r.read(n), v);
        }
        assert_eq!(r.read(3), 0);
    }

    #[test]
    fn truncates_back_to_an_earlier_length() {
        let value = |i: u32| i.wrapping_mul(0x9E37_79B9) >> 25;
        for cut in [0u64, 3, 7, 8, 31, 32, 33, 40, 63, 64, 69, 70] {
            let mut w = BitWriter::default();
            for i in 0..10 {
                w.put(value(i), 7);
            }
            let mut expected = BitWriter::default();
            for i in 0..10u32 {
                let start = u64::from(i) * 7;
                if start + 7 <= cut {
                    expected.put(value(i), 7);
                } else if start < cut {
                    let n = (cut - start) as u32;
                    expected.put(value(i) >> (7 - n), n);
                }
            }
            w.truncate(cut);
            assert_eq!(w.len_bits(), cut, "cut at {cut}");
            w.put(0b11, 2);
            expected.put(0b11, 2);
            w.align();
            expected.align();
            assert_eq!(w.bytes(), expected.bytes(), "cut at {cut}");
        }
    }
}
