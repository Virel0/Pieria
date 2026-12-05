use super::*;

#[test]
fn reads_least_significant_bits_first() {
    // The specification's example (2.1.5): 12 bits of 0x4B8 then ... packed.
    let mut b = Bits::new(&[0b1011_0110, 0b0000_0001, 0xFF, 0x00]);
    assert_eq!(b.read(1), Some(0));
    assert_eq!(b.read(3), Some(0b011));
    assert_eq!(b.read(5), Some(0b1_1011));
    assert_eq!(b.read(7), Some(0));
    assert_eq!(b.read(16), Some(0x00FF));
    assert_eq!(b.read(1), None);
}

#[test]
fn reads_32_bits_across_any_alignment() {
    let data: Vec<u8> = (0..40).map(|i| (i * 37 + 11) as u8).collect();
    for start in 0..17 {
        let mut b = Bits::new(&data);
        b.read(start).unwrap();
        let word = b.read(32).unwrap();
        let mut expect = 0u64;
        for i in 0..64 {
            let bit = u64::from(data[(start as usize + i) / 8] >> ((start as usize + i) % 8) & 1);
            expect |= bit << i;
        }
        assert_eq!(word, expect as u32, "start {start}");
    }
}

#[test]
fn the_end_of_the_packet_is_reported_and_stays() {
    let mut b = Bits::new(&[0xAA; 3]);
    assert_eq!(b.left(), 24);
    assert_eq!(b.read(20), Some(0xAAAAA & 0xFFFFF));
    assert_eq!(b.peek(8), (0b1010, 4));
    assert_eq!(b.read(5), None);
    assert_eq!(b.read(1), None);
    assert_eq!(b.left(), 0);
}

#[test]
fn ilog_counts_bits() {
    let cases = [
        (0, 0),
        (1, 1),
        (2, 2),
        (3, 2),
        (4, 3),
        (7, 3),
        (8, 4),
        (u32::MAX, 32),
    ];
    for (v, bits) in cases {
        assert_eq!(ilog(v), bits, "{v}");
    }
}
