use super::*;

/// Bytes from a string of '0's and '1's (spaces ignored), padded with zeros to a whole byte.
fn bits(pattern: &str) -> Vec<u8> {
    let digits: Vec<u8> = pattern
        .bytes()
        .filter(|b| *b != b' ')
        .map(|b| b - b'0')
        .collect();
    digits
        .chunks(8)
        .map(|chunk| {
            chunk
                .iter()
                .chain(std::iter::repeat(&0))
                .take(8)
                .fold(0, |byte, bit| (byte << 1) | bit)
        })
        .collect()
}

#[test]
fn reads_bits_most_significant_first_across_bytes() {
    let data = [0b1010_1100, 0b0101_0011, 0xFF];
    let mut r = BitReader::new(&data);
    assert!(r.read_bit().unwrap());
    assert_eq!(r.read_bits(3).unwrap(), 0b010);
    assert_eq!(r.read_bits(8).unwrap(), 0b1100_0101);
    assert_eq!(r.position(), 12);
    assert_eq!(r.peek_bits(4).unwrap(), 0b0011);
    assert_eq!(r.bits_left(), 12);
    assert_eq!(r.read_bits(12).unwrap(), 0b0011_1111_1111);
    assert_eq!(r.read_bits(0).unwrap(), 0);
}

#[test]
fn reads_all_64_bits_at_once() {
    let data = [0x01, 0x23, 0x45, 0x67, 0x89, 0xAB, 0xCD, 0xEF, 0x55];
    let mut r = BitReader::new(&data);
    r.skip_bits(4).unwrap();
    assert_eq!(r.read_bits(64).unwrap(), 0x1234_5678_9ABC_DEF5);
    assert!(r.peek_bits(65).is_err(), "more than 64 bits is refused");
}

#[test]
fn reading_past_the_end_names_where_the_data_ends_and_moves_nothing() {
    let data = [0xAB, 0xCD];
    let mut r = BitReader::new(&data);
    r.skip_bits(10).unwrap();
    assert_eq!(r.read_bits(7), Err(Error::Truncated { at: 2 }));
    assert_eq!(r.position(), 10, "a failed read doesn't move the reader");
    assert_eq!(r.skip_bits(7), Err(Error::Truncated { at: 2 }));
    assert_eq!(r.read_bits(6).unwrap(), 0b00_1101);
    assert_eq!(r.read_bit(), Err(Error::Truncated { at: 2 }));
    assert_eq!(
        BitReader::new(&[]).read_bit(),
        Err(Error::Truncated { at: 0 })
    );
}

#[test]
fn aligns_to_the_next_byte() {
    let data = [0xFF, 0x0F];
    let mut r = BitReader::new(&data);
    assert!(r.is_byte_aligned());
    r.align_to_byte();
    assert_eq!(r.position(), 0, "already aligned");
    r.skip_bits(3).unwrap();
    assert!(!r.is_byte_aligned());
    r.align_to_byte();
    assert_eq!(r.position(), 8);
    assert_eq!(r.read_bits(8).unwrap(), 0x0F);
    r.align_to_byte();
    assert_eq!(r.bits_left(), 0);
}

#[test]
fn reads_unsigned_and_signed_exp_golomb_codes() {
    // The codes for 0 to 6, then the signed reading of 1 to 4 (1, −1, 2, −2).
    let data = bits("1 010 011 00100 00101 00110 00111  010 011 00100 00101");
    let mut r = BitReader::new(&data);
    for want in 0..=6 {
        assert_eq!(r.read_ue().unwrap(), want);
    }
    for want in [1, -1, 2, -2] {
        assert_eq!(r.read_se().unwrap(), want);
    }
}

#[test]
fn the_longest_exp_golomb_code_reads_and_a_longer_one_is_refused() {
    let longest = bits(&format!("{}1{}", "0".repeat(32), "1".repeat(32)));
    assert_eq!(BitReader::new(&longest).read_ue().unwrap(), (1 << 33) - 2);
    assert_eq!(
        BitReader::new(&longest).read_se().unwrap(),
        -((1 << 32) - 1)
    );
    let too_long = bits(&format!("{}1{}", "0".repeat(33), "0".repeat(33)));
    assert!(matches!(
        BitReader::new(&too_long).read_ue(),
        Err(Error::Invalid { at: 0, .. })
    ));
    let cut_short = bits("0000 0001");
    assert_eq!(
        BitReader::new(&cut_short).read_ue(),
        Err(Error::Truncated { at: 1 })
    );
}
