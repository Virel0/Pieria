//! A bit writer for the headers of crafted streams (4.10).

/// Bits written most significant first.
#[derive(Debug, Clone, Default)]
pub(crate) struct Writer {
    bytes: Vec<u8>,
    /// Bits used of the last byte, 0 when it is full or there is none.
    used: u32,
}

impl Writer {
    /// `f(n)`: the low `n` bits of `value`.
    pub(crate) fn f(&mut self, value: u64, n: u32) -> &mut Self {
        for i in (0..n).rev() {
            if self.used == 0 {
                self.bytes.push(0);
            }
            let bit = ((value >> i) & 1) as u8;
            *self.bytes.last_mut().unwrap() |= bit << (7 - self.used);
            self.used = (self.used + 1) % 8;
        }
        self
    }

    /// One flag.
    pub(crate) fn flag(&mut self, value: bool) -> &mut Self {
        self.f(u64::from(value), 1)
    }

    /// `su(n)`: a signed value in `n` bits.
    pub(crate) fn su(&mut self, value: i64, n: u32) -> &mut Self {
        self.f(value as u64 & ((1 << n) - 1), n)
    }

    /// `le(n)`: `value` in `n` bytes, least significant first. The writer must be byte
    /// aligned.
    pub(crate) fn le(&mut self, value: u64, n: u32) -> &mut Self {
        for i in 0..n {
            self.f((value >> (8 * i)) & 0xFF, 8);
        }
        self
    }

    /// `byte_alignment( )`: zeros up to the next byte.
    pub(crate) fn align(&mut self) -> &mut Self {
        self.used = 0;
        self
    }

    /// `trailing_bits( )`: a one, then zeros up to the next byte.
    pub(crate) fn trailing(&mut self) -> &mut Self {
        self.f(1, 1).align()
    }

    /// The bytes written.
    pub(crate) fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// More whole bytes. The writer must be byte aligned.
    pub(crate) fn extend(&mut self, bytes: &[u8]) -> &mut Self {
        self.bytes.extend_from_slice(bytes);
        self
    }
}

/// `leb128( )` of `value`.
pub(crate) fn leb128(mut value: usize) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let byte = (value & 0x7F) as u8;
        value >>= 7;
        out.push(byte | if value > 0 { 0x80 } else { 0 });
        if value == 0 {
            return out;
        }
    }
}

/// An OBU of `obu_type` holding `payload`, with its size (5.3.1 and 5.3.2).
pub(crate) fn obu(obu_type: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![(obu_type << 3) | 0b10];
    out.extend(leb128(payload.len()));
    out.extend_from_slice(payload);
    out
}

/// As [`obu`], with an extension header naming the temporal layer the OBU belongs to.
pub(crate) fn obu_in_layer(obu_type: u8, payload: &[u8], temporal_id: u8) -> Vec<u8> {
    let mut out = vec![(obu_type << 3) | 0b110, temporal_id << 5];
    out.extend(leb128(payload.len()));
    out.extend_from_slice(payload);
    out
}
