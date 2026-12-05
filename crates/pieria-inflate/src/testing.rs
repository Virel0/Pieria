//! Writing deflate streams bit by bit for tests.

/// Bits packed from each byte's least significant bit up, as deflate stores them.
#[derive(Default)]
pub(crate) struct Writer {
    bytes: Vec<u8>,
    bits: u32,
}

impl Writer {
    /// `value`'s low `n` bits, least significant first: a header field or extra bits.
    pub(crate) fn field(mut self, value: u32, n: u32) -> Self {
        for i in 0..n {
            self.bit(value >> i & 1);
        }
        self
    }

    /// A Huffman code of `len` bits, most significant first.
    pub(crate) fn code(mut self, code: u32, len: u32) -> Self {
        for i in (0..len).rev() {
            self.bit(code >> i & 1);
        }
        self
    }

    /// Whole bytes, after skipping to the next byte.
    pub(crate) fn bytes(mut self, data: &[u8]) -> Self {
        self.bits = 0;
        self.bytes.extend_from_slice(data);
        self
    }

    pub(crate) fn finish(self) -> Vec<u8> {
        self.bytes
    }

    fn bit(&mut self, b: u32) {
        if self.bits == 0 {
            self.bytes.push(0);
        }
        *self.bytes.last_mut().unwrap() |= (b as u8) << self.bits;
        self.bits = (self.bits + 1) % 8;
    }
}

/// `deflate` wrapped as a zlib stream, with the default header and its checksum.
pub(crate) fn zlib(deflate: &[u8], data: &[u8]) -> Vec<u8> {
    [
        &[0x78, 0x9C][..],
        deflate,
        &crate::adler32(data).to_be_bytes(),
    ]
    .concat()
}
