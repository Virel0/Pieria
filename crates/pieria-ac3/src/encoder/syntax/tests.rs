use super::*;
use crate::encoder::tests::Noise;

#[test]
fn the_leading_word_zeroes_the_crc() {
    let mut noise = Noise::new(11);
    for len in [0usize, 1, 5, 200, 1199] {
        let data: Vec<u8> = (0..len)
            .map(|_| (noise.next() * 127.0 + 128.0) as u8)
            .collect();
        let word = solve_leading(crc16(&data), len);
        let mut whole = word.to_be_bytes().to_vec();
        whole.extend_from_slice(&data);
        assert_eq!(crc16(&whole), 0, "{len}");
    }
}

#[test]
fn the_last_crc_never_reads_as_a_sync_word() {
    // A three-byte frame body whose CRC is the sync word, its last bit (`crcrsv`) clear.
    let found = (0..=u16::MAX)
        .find(|&v| crc16(&[(v >> 8) as u8, v as u8, 0]) == 0x0b77)
        .unwrap();
    let mut bytes = vec![0x0b, 0x77];
    bytes.extend_from_slice(&found.to_be_bytes());
    bytes.extend_from_slice(&[0, 0, 0]);
    set_last_crc(&mut bytes, 2);
    assert_eq!(bytes[4], 1);
    assert_ne!(bytes[5..], [0x0b, 0x77]);
    assert_eq!(crc16(&bytes[2..]), 0);
}

#[test]
fn converter_strategies_follow_table_e_1_9() {
    assert_eq!(converter_strategy(&[1, 0, 0, 0, 0, 0]), 0);
    assert_eq!(converter_strategy(&[3, 3, 3, 3, 3, 3]), 31);
    assert_eq!(converter_strategy(&[2, 0, 1, 0, 0, 0]), 8);
    // No row has new exponents in blocks 0 and 5 alone with D15 in both: the nearest sends
    // them in the same blocks.
    assert_eq!(converter_strategy(&[1, 0, 0, 0, 0, 1]), 1);
}
