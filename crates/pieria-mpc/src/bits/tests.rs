#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use super::{Bits, ways};

/// Writes numbers as bits, highest first.
fn bytes(fields: &[(u32, u32)]) -> Vec<u8> {
    let bits = fields
        .iter()
        .map(|&(value, len)| format!("{value:0len$b}", len = len as usize));
    let mut bits: String = bits.collect();
    while !bits.len().is_multiple_of(8) {
        bits.push('0');
    }
    let byte = |i: usize| u8::from_str_radix(&bits[i..i + 8], 2).unwrap();
    (0..bits.len()).step_by(8).map(byte).collect()
}

#[test]
fn bits_come_highest_first_and_zeros_past_the_end() {
    let data = [0b1010_0101, 0xFF, 0x01, 0x80, 0x7F];
    let mut bits = Bits::new(&data);
    assert_eq!(bits.read(4), 0b1010);
    assert_eq!(bits.peek16(), 0b0101_1111_1111_0000);
    bits.take(5);
    assert_eq!(bits.read(0), 0);
    assert_eq!(bits.read(31), 0b111_1111_0000_0001_1000_0000_0111_1111);
    assert_eq!(bits.position(), 40);
    assert!(!bits.overrun());
    assert_eq!(bits.read(32), 0);
    assert!(bits.overrun());
}

#[test]
fn a_number_of_a_range_takes_a_bit_less_where_it_can() {
    // Of 0 to 4, three take two bits and two take three.
    let data = bytes(&[
        (0b00, 2),
        (0b01, 2),
        (0b10, 2),
        (0b110, 3),
        (0b111, 3),
        (1, 1),
    ]);
    let mut bits = Bits::new(&data);
    let read: Vec<u32> = (0..5).map(|_| bits.up_to(4)).collect();
    assert_eq!(read, [0, 1, 2, 3, 4]);
    assert_eq!(bits.up_to(0), 0);
    assert_eq!(bits.position(), 12);
}

#[test]
fn choices_number_every_set_once() {
    let ways = ways();
    assert_eq!((ways[0][3], ways[2][4], ways[5][4]), (1, 6, 0));
    assert_eq!(ways[16][32], 601_080_390);
    // The six sets of two of four things, in the order of the numbers their bits make: the
    // first two take two bits, the others three.
    let codes = [
        (0b00, 2),
        (0b01, 2),
        (0b100, 3),
        (0b101, 3),
        (0b110, 3),
        (0b111, 3),
    ];
    let sets = [0b0011, 0b0101, 0b0110, 0b1001, 0b1010, 0b1100];
    for (code, set) in codes.into_iter().zip(sets) {
        let data = bytes(&[code]);
        let mut bits = Bits::new(&data);
        assert_eq!(bits.choice(&ways, 2, 4), set);
        assert_eq!(bits.position(), code.1 as usize);
    }
}
