//! Where a frame's fields go: a [`Writer`] packs them most significant bit first, and a
//! [`Counter`] only counts them, so the encoder can measure the side information with the same
//! code that writes it.

/// Takes a frame's fields in order.
pub(crate) trait Sink {
    /// Puts the low `n` bits of `value`, `n` from 0 to 32.
    fn put(&mut self, value: u32, n: u32);

    /// Puts one bit.
    fn flag(&mut self, on: bool) {
        self.put(u32::from(on), 1);
    }

    /// How many bits have been put.
    fn bits(&self) -> usize;
}

/// Counts bits.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Counter(pub(crate) usize);

impl Sink for Counter {
    fn put(&mut self, _value: u32, n: u32) {
        self.0 += n as usize;
    }

    fn bits(&self) -> usize {
        self.0
    }
}

/// Packs bits into bytes.
#[derive(Debug, Clone, Default)]
pub(crate) struct Writer {
    bytes: Vec<u8>,
    /// Bits not yet in `bytes`, in the low `held` bits.
    acc: u64,
    held: u32,
}

impl Writer {
    /// An empty writer that keeps `bytes`' allocation.
    pub(crate) fn reuse(mut bytes: Vec<u8>) -> Self {
        bytes.clear();
        Self {
            bytes,
            acc: 0,
            held: 0,
        }
    }

    /// Zero bits up to `bits` in all, then the bytes; nothing is cut if more were put.
    pub(crate) fn finish(mut self, bits: usize) -> Vec<u8> {
        while self.bits() < bits {
            let n = (bits - self.bits()).min(32) as u32;
            self.put(0, n);
        }
        let pad = (8 - self.held % 8) % 8;
        self.put(0, pad);
        // What's left is whole bytes, fewer than four.
        let held = self.held;
        for k in (0..held / 8).rev() {
            self.bytes.push((self.acc >> (8 * k)) as u8);
        }
        self.bytes
    }
}

impl Sink for Writer {
    fn put(&mut self, value: u32, n: u32) {
        if n == 0 {
            return;
        }
        let mask = if n >= 32 { u32::MAX } else { (1 << n) - 1 };
        self.acc = self.acc << n | u64::from(value & mask);
        self.held += n;
        // Fewer than 32 bits were held, so at most 63 are now; whole words go out at once.
        if self.held >= 32 {
            self.held -= 32;
            self.bytes
                .extend_from_slice(&((self.acc >> self.held) as u32).to_be_bytes());
        }
    }

    fn bits(&self) -> usize {
        self.bytes.len() * 8 + self.held as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packs_most_significant_first() {
        let mut w = Writer::default();
        w.put(0x0b77, 16);
        w.put(0b101, 3);
        w.flag(true);
        w.put(0xffff_ffff, 32);
        assert_eq!(w.bits(), 52);
        assert_eq!(
            w.finish(64),
            [0x0b, 0x77, 0xbf, 0xff, 0xff, 0xff, 0xf0, 0x00]
        );
        let mut c = Counter::default();
        c.put(3, 7);
        c.flag(false);
        assert_eq!(c.bits(), 8);
    }
}
