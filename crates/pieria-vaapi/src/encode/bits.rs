//! Writing the headers Pieria hands the driver: fields most significant bit first, exp-Golomb
//! codes (H.264 clause 9.1, H.265 clause 9.2), and NAL units with their start code and
//! emulation prevention bytes.

/// A bit string being written.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Bits {
    bytes: Vec<u8>,
    /// Bits written so far.
    len: u64,
}

impl Bits {
    /// Writes the low `width` bits of `value`, at most 32.
    pub(crate) fn u(&mut self, value: u32, width: u32) {
        for i in (0..width.min(32)).rev() {
            self.bit((value >> i) & 1 == 1);
        }
    }

    /// Writes one bit.
    pub(crate) fn flag(&mut self, set: bool) {
        self.bit(set);
    }

    /// Writes `ue(v)`: values up to 2^32 - 2.
    pub(crate) fn ue(&mut self, value: u32) {
        let code = u64::from(value) + 1;
        let width = u64::BITS - code.leading_zeros();
        for _ in 1..width {
            self.bit(false);
        }
        for i in (0..width).rev() {
            self.bit((code >> i) & 1 == 1);
        }
    }

    /// Writes `se(v)`.
    pub(crate) fn se(&mut self, value: i32) {
        let magnitude = value.unsigned_abs();
        let mapped = if value > 0 {
            magnitude.saturating_mul(2) - 1
        } else {
            magnitude.saturating_mul(2)
        };
        self.ue(mapped);
    }

    /// Writes `rbsp_trailing_bits()`: a one, then zeros to the byte's end.
    pub(crate) fn trailing(&mut self) {
        self.bit(true);
        while !self.len.is_multiple_of(8) {
            self.bit(false);
        }
    }

    /// Bits written so far.
    pub(crate) fn len(&self) -> u64 {
        self.len
    }

    /// The bytes written, the last one padded with zeros.
    pub(crate) fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    fn bit(&mut self, set: bool) {
        if self.len.is_multiple_of(8) {
            self.bytes.push(0);
        }
        if set && let Some(last) = self.bytes.last_mut() {
            *last |= 0x80 >> (self.len % 8);
        }
        self.len += 1;
    }
}

/// A whole NAL unit as Annex B: a four-byte start code, `header`, then `rbsp` with emulation
/// prevention bytes put in.
pub(crate) fn nal_unit(header: &[u8], rbsp: &[u8]) -> Vec<u8> {
    let mut unit = vec![0, 0, 0, 1];
    unit.extend_from_slice(header);
    unit.extend(pieria_headers::nal::emulation_prevented(rbsp));
    unit
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_exp_golomb_codes() {
        let mut bits = Bits::default();
        bits.ue(0); // 1
        bits.ue(3); // 00100
        bits.se(-2); // ue(4): 00101
        bits.se(1); // ue(1): 010
        assert_eq!(bits.len(), 1 + 5 + 5 + 3);
        bits.trailing();
        assert_eq!(bits.bytes(), [0b1001_0000, 0b1010_1010]);
    }

    #[test]
    fn writes_fields_most_significant_bit_first() {
        let mut bits = Bits::default();
        bits.u(0b101, 3);
        bits.flag(true);
        bits.u(0x3c, 8);
        assert_eq!(bits.bytes(), [0b1011_0011, 0b1100_0000]);
        assert_eq!(bits.len(), 12);
    }

    #[test]
    fn prevents_start_code_emulation() {
        assert_eq!(
            nal_unit(&[0x67], &[0, 0, 1, 5]),
            [0, 0, 0, 1, 0x67, 0, 0, 3, 1, 5]
        );
    }
}
