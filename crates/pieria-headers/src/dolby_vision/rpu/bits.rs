//! Writing an RPU's bits, and holding runs of bits copied without being read.

use pieria_bits::BitReader;
use pieria_core::Error;

/// A run of bits kept as they were, most significant bit first: what an RPU carries that the
/// conversion copies without reading, such as display management extension blocks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RawBits {
    bytes: Vec<u8>,
    /// How many bits of `bytes` belong to the run; the last byte's unused bits are zero.
    len: u64,
}

impl RawBits {
    /// The next `n` bits of `r`. `n` must be no more than the bits left, so the copy is never
    /// larger than the data it comes from.
    pub(crate) fn read(r: &mut BitReader<'_>, n: u64) -> Result<Self, Error> {
        if n > r.bits_left() {
            return Err(Error::Truncated {
                at: r.position() / 8,
            });
        }
        let mut bytes = Vec::with_capacity(usize::try_from(n.div_ceil(8)).unwrap_or(0));
        let mut left = n;
        while left >= 8 {
            bytes.push(u8::try_from(r.read_bits(8)?).unwrap_or(0));
            left -= 8;
        }
        if left > 0 {
            let width = u32::try_from(left).unwrap_or(0);
            let bits = u8::try_from(r.read_bits(width)?).unwrap_or(0);
            bytes.push(bits << (8 - width));
        }
        Ok(Self { bytes, len: n })
    }

    /// The first `len` bits of `bytes`, most significant first; `None` if `bytes` is too short.
    pub fn new(mut bytes: Vec<u8>, len: u64) -> Option<Self> {
        let whole = usize::try_from(len.div_ceil(8)).ok()?;
        if bytes.len() < whole {
            return None;
        }
        bytes.truncate(whole);
        let spare = u32::try_from((8 - len % 8) % 8).unwrap_or(0);
        if let Some(last) = bytes.last_mut() {
            *last &= 0xFFu8 << spare;
        }
        Some(Self { bytes, len })
    }

    /// The run's bytes, its last one padded with zero bits.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The run's length in bits.
    pub fn len(&self) -> u64 {
        self.len
    }

    /// Whether the run holds no bits.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Whether every bit of the run is zero.
    pub fn is_zero(&self) -> bool {
        self.bytes.iter().all(|&b| b == 0)
    }
}

/// Writes bits most significant first into a growing buffer.
#[derive(Debug, Default)]
pub(crate) struct BitWriter {
    bytes: Vec<u8>,
    /// Bits of the byte being filled, in its low `held` bits.
    current: u32,
    held: u32,
}

impl BitWriter {
    /// The low `n` bits of `value`, `n` from 0 to 64, a byte's worth at a time.
    pub(crate) fn put(&mut self, value: u64, n: u32) {
        let mut left = n.min(64);
        while left > 0 {
            let take = (8 - self.held).min(left);
            let bits = (value >> (left - take)) & ((1u64 << take) - 1);
            self.current = (self.current << take) | u32::try_from(bits).unwrap_or(0);
            self.held += take;
            left -= take;
            if self.held == 8 {
                self.bytes
                    .push(u8::try_from(self.current & 0xFF).unwrap_or(0));
                self.current = 0;
                self.held = 0;
            }
        }
    }

    pub(crate) fn bit(&mut self, bit: bool) {
        self.put(u64::from(bit), 1);
    }

    pub(crate) fn flag(&mut self, flag: bool) {
        self.bit(flag);
    }

    /// An unsigned exp-Golomb code, `ue(v)`: as many zeros as the value plus one has bits after
    /// its leading one, then the value plus one.
    pub(crate) fn ue(&mut self, value: u64) {
        let code = u128::from(value) + 1;
        let bits = 128 - code.leading_zeros();
        self.put(0, bits - 1);
        // Codes past 64 bits come only from values past 2^64 − 2, which no field holds.
        self.put(u64::try_from(code).unwrap_or(u64::MAX), bits.min(64));
    }

    /// A signed exp-Golomb code, `se(v)`: 1, −1, 2, −2… as the unsigned codes after zero.
    pub(crate) fn se(&mut self, value: i64) {
        let magnitude = value.unsigned_abs();
        let code = if value > 0 {
            magnitude.saturating_mul(2) - 1
        } else {
            magnitude.saturating_mul(2)
        };
        self.ue(code);
    }

    /// A run of bits copied as it was.
    pub(crate) fn raw(&mut self, bits: &RawBits) {
        let mut left = bits.len;
        for &byte in &bits.bytes {
            let take = u32::try_from(left.min(8)).unwrap_or(8);
            self.put(u64::from(byte >> (8 - take)), take);
            left = left.saturating_sub(8);
        }
    }

    /// How many bits have been written.
    pub(crate) fn len_bits(&self) -> u64 {
        u64::try_from(self.bytes.len())
            .unwrap_or(u64::MAX)
            .saturating_mul(8)
            .saturating_add(u64::from(self.held))
    }

    /// Zero bits to the next byte boundary.
    pub(crate) fn align(&mut self) {
        while self.held != 0 {
            self.bit(false);
        }
    }

    /// The bytes written, after aligning to a byte.
    pub(crate) fn into_bytes(mut self) -> Vec<u8> {
        self.align();
        self.bytes
    }
}
