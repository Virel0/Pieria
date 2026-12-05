use super::*;

#[test]
fn reads_fields_across_bytes() {
    let data = [
        0b1011_0011,
        0b0101_1100,
        0xff,
        0x00,
        0x12,
        0x34,
        0x56,
        0x78,
        0x9a,
    ];
    let mut r = Bits::new(&data);
    assert_eq!(r.read(3).unwrap(), 0b101);
    assert_eq!(r.read(7).unwrap(), 0b100_1101);
    assert_eq!(r.peek(4), 0b0111);
    assert_eq!(r.signed(4).unwrap(), 7);
    assert_eq!(r.signed(4).unwrap(), 3);
    assert_eq!(r.signed(4).unwrap(), -1);
    assert_eq!(r.position(), 22);
    r.skip(10).unwrap();
    assert_eq!(r.read(32).unwrap(), 0x1234_5678);
    assert_eq!(r.read(0).unwrap(), 0);
}

#[test]
fn stops_at_the_end() {
    let data = [0xa5, 0x5a];
    let mut r = Bits::new(&data);
    assert_eq!(r.peek(24), 0xa5_5a00);
    assert!(r.read(17).is_err());
    assert_eq!(r.read(16).unwrap(), 0xa55a);
    assert!(matches!(r.flag(), Err(Error::Truncated { at: 2 })));
    assert_eq!(Bits::new(&[]).peek(8), 0);
}
