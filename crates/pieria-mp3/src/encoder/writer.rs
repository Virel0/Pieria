//! A most-significant-bit-first bit writer into a byte vector.

/// Writes bits, highest first.
#[derive(Debug, Default, Clone)]
pub(crate) struct Writer {
    bytes: Vec<u8>,
    /// Bits waiting in the low end of `word`.
    word: u64,
    pending: u32,
}

impl Writer {
    /// A writer that appends to `bytes` (its memory reused).
    pub(crate) fn into(mut bytes: Vec<u8>) -> Self {
        bytes.clear();
        Self {
            bytes,
            word: 0,
            pending: 0,
        }
    }

    /// Writes the low `n` bits of `value`, `n` at most 32.
    #[inline]
    pub(crate) fn put(&mut self, value: u32, n: u32) {
        if n == 0 {
            return;
        }
        let n = n.min(32);
        let mask = if n == 32 { u32::MAX } else { (1 << n) - 1 };
        self.word = self.word << n | u64::from(value & mask);
        self.pending += n;
        while self.pending >= 8 {
            self.pending -= 8;
            self.bytes.push((self.word >> self.pending) as u8);
        }
    }

    /// Bits written so far.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        8 * self.bytes.len() + self.pending as usize
    }

    /// The bytes, the last one filled out with zeros.
    pub(crate) fn finish(mut self) -> Vec<u8> {
        if self.pending > 0 {
            let pad = 8 - self.pending;
            self.put(0, pad);
        }
        self.bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bits::Bits;

    #[test]
    fn writes_what_the_reader_reads() {
        let mut w = Writer::default();
        let fields = [
            (0b101, 3),
            (0x7FF, 11),
            (0, 1),
            (0xDEAD_BEEF, 32),
            (1, 1),
            (0x1F, 5),
        ];
        for (v, n) in fields {
            w.put(v, n);
        }
        assert_eq!(w.len(), 53);
        let bytes = w.finish();
        assert_eq!(bytes.len(), 7);
        let mut r = Bits::new(&bytes, 0);
        for (v, n) in fields {
            assert_eq!(r.read(n), v);
        }
        assert_eq!(r.read(3), 0);
    }
}
