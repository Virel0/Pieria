use super::*;

#[test]
fn numbers_are_a_length_then_their_lower_bits() {
    // 0; 1; then 5: three ones, a zero, then 01 (the bits below the top one, lowest first).
    let mut bits = Bits::new(&[0b1011_1010, 0]);
    assert_eq!(number(&mut bits).unwrap(), 0);
    assert_eq!(number(&mut bits).unwrap(), 1);
    assert_eq!(number(&mut bits).unwrap(), 5);
    // A length of 32 makes ffmpeg's decoder give its block as silence.
    let mut bits = Bits::new(&[0xFF; 6]);
    assert!(number(&mut bits).is_err());
}

#[test]
fn counts_of_ones_escape_only_at_exactly_16() {
    // 17 ones and a zero count 17; 16 and a zero are followed by a number (here 1).
    let mut bits = Bits::new(&[0xFF, 0xFF, 0x01, 0b0000_0000]);
    assert_eq!(count_ones(&mut bits), 17);
    let mut bits = Bits::new(&[0xFF, 0xFF, 0x00]);
    assert_eq!(count_ones(&mut bits), 16);
    // 40 ones stop at 33.
    let mut bits = Bits::new(&[0xFF; 5]);
    assert_eq!(count_ones(&mut bits), 33);
}

#[test]
fn codes_take_one_bit_more_only_past_the_extras() {
    // Codes 0 to 5: 3 bits wide, two extras, so 0 and 1 take two bits and the rest three.
    let mut bits = Bits::new(&[0b0000_0001]);
    assert_eq!(code(&mut bits, 5), 1);
    let mut bits = Bits::new(&[0b0000_0111]);
    assert_eq!(code(&mut bits, 5), 5);
    let mut bits = Bits::new(&[0]);
    assert_eq!(code(&mut bits, 0), 0);
}

#[test]
fn medians_move_up_by_fives_and_down_by_twos() {
    let mut m = [1024, 1024, 1024];
    assert_eq!(range(&mut m, 0), (0, 64));
    assert_eq!(m, [1024 - 2 * 8, 1024, 1024]);
    let mut m = [1024, 1024, 1024];
    assert_eq!(range(&mut m, 3), (65 * 3, 65 * 4 - 1));
    assert_eq!(m, [1024 + 5 * 9, 1024 + 5 * 17, 1024 + 5 * 33]);
}

#[test]
fn silence_is_a_run_of_zeros() {
    // With every median 0, a run of 16 zeros: five ones, a zero, then 0000.
    let mut bits = Bits::new(&[0b0001_1111, 0]);
    let mut out = [7; 16];
    Words::new([[0; 3]; 2])
        .decode(&mut bits, &mut out, true)
        .unwrap();
    assert_eq!(out, [0; 16]);
}

/// A small xorshift generator, so that the test needs no crate.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    /// Random bytes, or ones mostly so that counts run long and escape, or zeros mostly.
    fn bytes(&mut self) -> Vec<u8> {
        let len = self.below(400) as usize;
        let kind = self.below(3);
        (0..len)
            .map(|_| match (kind, self.below(4)) {
                (1, 0..=2) => 0xFF,
                (2, 0..=2) => 0,
                _ => self.next() as u8,
            })
            .collect()
    }

    /// Medians below 2, which start runs of zeros, middling ones, or any up to the 32-bit
    /// extremes, where their moves wrap.
    fn median(&mut self) -> u32 {
        match self.below(4) {
            0 => self.below(3) as u32,
            1 => self.below(1 << 16) as u32,
            2 => u32::MAX - self.below(1 << 12) as u32,
            _ => (self.next() as u32) >> self.below(32),
        }
    }
}

#[test]
fn residuals_read_at_once_are_the_residuals_read_a_part_at_a_time() {
    let mut random = Random(0x9E37_79B9_7F4A_7C15);
    for round in 0..4000 {
        let data = random.bytes();
        let medians = [0; 2].map(|_| [0; 3].map(|_| random.median()));
        let stereo = random.below(2) == 1;
        let (mut fast, mut slow) = (Words::new(medians), Words::new(medians));
        let (mut fast_bits, mut slow_bits) = (Bits::new(&data), Bits::new(&data));
        for i in 0..data.len() * 2 {
            let channel = if stereo { i % 2 } else { 0 };
            let a = fast.word_from(&mut fast_bits, channel, true);
            let b = slow.word_from(&mut slow_bits, channel, false);
            assert_eq!(a, b, "round {round}, residual {i}");
            if a.is_err() {
                break;
            }
        }
        assert_eq!(fast.medians, slow.medians, "round {round}");
        assert_eq!(fast_bits.overran(), slow_bits.overran(), "round {round}");
        assert_eq!(fast_bits.read(32), slow_bits.read(32), "round {round}");
        assert_eq!(fast_bits.read(32), slow_bits.read(32), "round {round}");
    }
}
