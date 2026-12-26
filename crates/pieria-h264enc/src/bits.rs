//! Writing the bits of parameter sets and slice headers (ITU-T H.264, 7.2 and 9.1), and NAL
//! units in the byte stream format (7.4.1 and annex B).

/// Bits written most significant first into bytes.
#[derive(Debug, Default)]
pub(crate) struct BitWriter {
    bytes: Vec<u8>,
    /// Bits used in the last byte, 0 when it is full or there is none.
    used: u32,
}

impl BitWriter {
    /// One bit.
    pub(crate) fn flag(&mut self, set: bool) {
        if self.used == 0 {
            self.bytes.push(0);
        }
        if set && let Some(last) = self.bytes.last_mut() {
            *last |= 0x80 >> self.used;
        }
        self.used = (self.used + 1) % 8;
    }

    /// `u(n)`: `value`'s low `n` bits, at most 32.
    pub(crate) fn u(&mut self, n: u32, value: u32) {
        for i in (0..n).rev() {
            self.flag((value >> i) & 1 == 1);
        }
    }

    /// `ue(v)` (9.1): an Exp-Golomb code.
    pub(crate) fn ue(&mut self, value: u32) {
        let code = u64::from(value) + 1;
        let length = 64 - code.leading_zeros();
        for _ in 1..length {
            self.flag(false);
        }
        for i in (0..length).rev() {
            self.flag((code >> i) & 1 == 1);
        }
    }

    /// `se(v)` (9.1.1): positive values take the odd codes.
    pub(crate) fn se(&mut self, value: i32) {
        let twice = value.unsigned_abs() * 2;
        self.ue(if value > 0 { twice - 1 } else { twice });
    }

    /// `rbsp_trailing_bits()` (7.3.2.11): a one, then zeros to the end of the byte.
    pub(crate) fn trailing(mut self) -> Vec<u8> {
        self.flag(true);
        self.bytes
    }

    /// `cabac_alignment_one_bit` (7.3.4): ones to the end of the byte.
    pub(crate) fn align_ones(mut self) -> Vec<u8> {
        while self.used != 0 {
            self.flag(true);
        }
        self.bytes
    }
}

/// The bytes [`nal`] starts with that aren't the NAL unit's.
pub(crate) const START_CODE: usize = 4;

/// A `cabac_zero_word` with the emulation prevention byte it needs (7.4.2.10).
pub(crate) const ZERO_WORD: [u8; 3] = [0, 0, 3];

/// How many [`ZERO_WORD`]s come after a picture's one slice of `bytes` in its NAL unit, `bins`
/// and `blocks` macroblocks, so that a decoder has no more bins to get through than 32 for each
/// three bytes and a 32nd of the samples' bits (7.4.2.10, 9.3.4.6). Large levels need them: their
/// long prefixes take next to no bits.
pub(crate) fn zero_words(bins: u64, bytes: usize, blocks: usize) -> usize {
    let least = least_bytes(bins, blocks as u64);
    least.saturating_sub(bytes as u64).div_ceil(3) as usize
}

/// The bytes a slice of `bins` bins and `blocks` macroblocks takes at least, padded or not.
pub(crate) fn least_bytes(bins: u64, blocks: u64) -> u64 {
    const RAW_BITS: u64 = 384 * 8;
    let past = (32 * bins).saturating_sub(RAW_BITS * blocks);
    (3 * past).div_ceil(1024)
}

/// The most bins a slice of `blocks` macroblocks and `bits` bits has without being padded past
/// them: [`least_bytes`] the other way round.
pub(crate) fn most_bins(bits: u64, blocks: u64) -> u64 {
    (4 * bits + 288 * blocks) / 3
}

/// Adds to `out` a NAL unit of header byte `header` and payload `rbsp`, after a start code of
/// four bytes, with an emulation prevention byte wherever the payload would hold two zeros and
/// a byte of 3 or less (7.4.1.1).
pub(crate) fn nal(out: &mut Vec<u8>, header: u8, rbsp: &[u8]) {
    out.extend_from_slice(&[0, 0, 0, 1, header]);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exp_golomb_codes_are_table_9_2s() {
        let code = |v| {
            let mut w = BitWriter::default();
            w.ue(v);
            w.align_ones()
        };
        assert_eq!(code(0), [0b1111_1111]);
        assert_eq!(code(1), [0b0101_1111]);
        assert_eq!(code(2), [0b0111_1111]);
        assert_eq!(code(3), [0b0010_0111]);
        assert_eq!(code(8), [0b0001_0011]);
        let mut w = BitWriter::default();
        for v in [0, 1, -1, 2, -2] {
            w.se(v);
        }
        // 1, 010, 011, 00100, 00101, then the stop bit.
        assert_eq!(w.trailing(), [0b1010_0110, 0b0100_0010, 0b1100_0000]);
    }

    #[test]
    fn padding_brings_the_bins_within_their_bound() {
        // 7.4.2.10: no more bins than 32 / 3 for each byte and 96 for each macroblock.
        let within = |bins: u64, bytes: u64, blocks: u64| 3 * bins <= 32 * bytes + 288 * blocks;
        assert_eq!(zero_words(96, 0, 1), 0);
        assert_eq!(zero_words(97, 0, 1), 1);
        assert_eq!(zero_words(128, 3, 1), 0);
        assert_eq!(zero_words(129, 3, 1), 1);
        for bins in (0..400_000).step_by(997) {
            for bytes in [0, 5, 1_000, 20_000] {
                let words = zero_words(bins, bytes, 99) as u64;
                let bytes = bytes as u64;
                assert!(within(bins, bytes + 3 * words, 99), "{bins} in {bytes}");
                assert!(words == 0 || !within(bins, bytes + 3 * words - 3, 99));
                let most = most_bins(8 * bytes, 99);
                assert!(within(most, bytes, 99) && !within(most + 1, bytes, 99));
            }
        }
    }

    #[test]
    fn emulation_prevention_comes_out_as_the_reader_expects() {
        // Every payload of up to six bytes from the values that matter, read back.
        let values = [0u8, 1, 3, 4];
        for n in 0..4usize.pow(6) {
            let mut payload: Vec<u8> = (0..6).map(|i| values[(n >> (2 * i)) & 3]).collect();
            payload.push(0x80);
            let mut out = Vec::new();
            nal(&mut out, 0x65, &payload);
            let body = &out[5..];
            assert!(body.windows(3).all(|w| !matches!(w, [0, 0, 0..=2])));
            assert_eq!(pieria_headers::nal::rbsp(body), payload, "{payload:?}");
            assert_eq!(pieria_headers::nal::annex_b(&out).len(), 1);
        }
    }
}
