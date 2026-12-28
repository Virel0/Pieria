//! Writing the bits of parameter sets and slice headers, and NAL units in the byte stream
//! format. ITU-T H.264 (7.2, 9.1, 7.4.1 and annex B) and ITU-T H.265 (7.2, 9.2, 7.4.2 and
//! annex B) say the same of them.

/// Bits written most significant first into bytes.
#[derive(Debug, Default)]
pub struct BitWriter {
    bytes: Vec<u8>,
    /// Bits used in the last byte, 0 when it is full or there is none.
    used: u32,
}

impl BitWriter {
    /// One bit.
    pub fn flag(&mut self, set: bool) {
        if self.used == 0 {
            self.bytes.push(0);
        }
        if set && let Some(last) = self.bytes.last_mut() {
            *last |= 0x80 >> self.used;
        }
        self.used = (self.used + 1) % 8;
    }

    /// `u(n)`: `value`'s low `n` bits, at most 32.
    pub fn u(&mut self, n: u32, value: u32) {
        for i in (0..n).rev() {
            self.flag((value >> i) & 1 == 1);
        }
    }

    /// `ue(v)`: an Exp-Golomb code.
    pub fn ue(&mut self, value: u32) {
        let code = u64::from(value) + 1;
        let length = 64 - code.leading_zeros();
        for _ in 1..length {
            self.flag(false);
        }
        for i in (0..length).rev() {
            self.flag((code >> i) & 1 == 1);
        }
    }

    /// `se(v)`: positive values take the odd codes.
    pub fn se(&mut self, value: i32) {
        let twice = value.unsigned_abs() * 2;
        self.ue(if value > 0 { twice - 1 } else { twice });
    }

    /// `rbsp_trailing_bits()`, which is `byte_alignment()` too: a one, then zeros to the end of
    /// the byte.
    pub fn trailing(mut self) -> Vec<u8> {
        self.flag(true);
        self.bytes
    }

    /// Ones to the end of the byte.
    pub fn align_ones(mut self) -> Vec<u8> {
        while self.used != 0 {
            self.flag(true);
        }
        self.bytes
    }
}

/// The bytes [`unit`] starts with that aren't the NAL unit's.
pub const START_CODE: usize = 4;

/// Adds to `out` a NAL unit of header bytes `header` and payload `rbsp`, after a start code of
/// four bytes, with an emulation prevention byte wherever the payload would hold two zeros and
/// a byte of 3 or less. The header's last byte isn't zero.
pub fn unit(out: &mut Vec<u8>, header: &[u8], rbsp: &[u8]) {
    out.extend_from_slice(&[0, 0, 0, 1]);
    out.extend_from_slice(header);
    escaped(out, rbsp);
}

/// Adds `rbsp` to `out` with its emulation prevention bytes. What `out` ends with must not be
/// zero, nor may `rbsp` end with a zero that more follows.
pub fn escaped(out: &mut Vec<u8>, rbsp: &[u8]) {
    out.reserve(rbsp.len() + rbsp.len() / 256);
    // Whole runs are copied between the few places that need the byte: after two zeros.
    let mut copied = 0;
    let mut i = 0;
    while let Some(pair) = rbsp.get(i..i + 3) {
        match *pair {
            [0, 0, 0..=3] => {
                out.extend_from_slice(rbsp.get(copied..i + 2).unwrap_or_default());
                out.push(3);
                copied = i + 2;
                i += 2;
            }
            [_, 0, _] => i += 1,
            [_, _, _] => i += 2,
            _ => break,
        }
    }
    let rest = rbsp.get(copied..).unwrap_or_default();
    out.extend_from_slice(rest);
    // A payload never ends in a zero byte: its last byte holds the stop bit.
}
