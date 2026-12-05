//! Writing Vorbis bit streams for tests.

/// Packs values least significant bit first, as Vorbis reads them.
#[derive(Default)]
pub struct Writer {
    pub bytes: Vec<u8>,
    bits: usize,
}

impl Writer {
    /// Appends the low `n` bits of `value`.
    pub fn put(&mut self, n: u32, value: u64) -> &mut Self {
        for i in 0..n {
            if self.bits.is_multiple_of(8) {
                self.bytes.push(0);
            }
            let bit = (value >> i) & 1;
            *self.bytes.last_mut().unwrap() |= (bit as u8) << (self.bits % 8);
            self.bits += 1;
        }
        self
    }

    /// Appends a Huffman codeword of `len` bits, its first bit first.
    pub fn code(&mut self, len: u32, codeword: u32) -> &mut Self {
        for i in (0..len).rev() {
            self.put(1, u64::from(codeword >> i & 1));
        }
        self
    }

    /// A codebook header: `dimensions`, every entry's length listed (0 for unused, as a sparse
    /// book), and lookup type 0.
    pub fn codebook(&mut self, dimensions: u32, lengths: &[u32]) -> &mut Self {
        self.put(24, 0x56_4342)
            .put(16, u64::from(dimensions))
            .put(24, lengths.len() as u64);
        let sparse = lengths.contains(&0);
        self.put(1, 0).put(1, u64::from(sparse));
        for &l in lengths {
            if sparse {
                self.put(1, u64::from(l > 0));
            }
            if l > 0 {
                self.put(5, u64::from(l - 1));
            }
        }
        self
    }
}

/// The packed float for `mantissa × 2^exponent`, as `float32_unpack` reads it.
pub fn packed_float(mantissa: i32, exponent: i32) -> u64 {
    let sign = if mantissa < 0 { 1u64 << 31 } else { 0 };
    sign | (((exponent + 788) as u64) << 21) | u64::from(mantissa.unsigned_abs())
}
