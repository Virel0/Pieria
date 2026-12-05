use super::*;

fn padded(bytes: &[u8]) -> Vec<u8> {
    let mut v = bytes.to_vec();
    v.extend_from_slice(&[0; PADDING]);
    v
}

#[test]
fn reads_across_bytes() {
    let data = padded(&[0b1010_1100, 0b0101_0011, 0xff]);
    let mut r = Bits::new(&data, 3);
    assert_eq!(r.read(3).unwrap(), 0b101);
    assert_eq!(r.read(7).unwrap(), 0b011_0001);
    assert!(!r.flag().unwrap());
    assert_eq!(r.read(0).unwrap(), 0);
    assert_eq!(r.read(13).unwrap(), 0b1_0011_1111_1111);
    assert_eq!(r.position(), 24);
}

#[test]
fn stops_at_the_frame_end_not_the_padding() {
    let data = padded(&[0xff, 0xff]);
    let mut r = Bits::new(&data, 2);
    assert_eq!(r.read(16).unwrap(), 0xffff);
    assert_eq!(r.read(1), Err(Error::Truncated { at: 2 }));
    let mut r = Bits::new(&data, 2);
    assert!(r.skip(17).is_err());
    assert!(r.skip(16).is_ok());
    let mut r = Bits::new(&data, 2);
    assert!(r.read(17).is_err());
}

#[test]
fn a_length_past_the_data_is_cut_to_it() {
    let data = padded(&[0x80]);
    let mut r = Bits::new(&data, 100);
    assert!(r.read(8).is_ok());
    assert!(r.read(1).is_err());
}

#[test]
fn skips_near_and_far_then_reads_on() {
    let bytes: Vec<u8> = (0..40u8).collect();
    let data = padded(&bytes);
    let mut r = Bits::new(&data, bytes.len());
    r.skip(3).unwrap();
    assert_eq!(r.read(5).unwrap(), 0);
    r.skip(8 * 20 + 4).unwrap();
    // Byte 21 is 0x15: its low four bits, then byte 22.
    assert_eq!(r.read(4).unwrap(), 0x5);
    assert_eq!(r.read(8).unwrap(), 22);
    assert_eq!(r.position(), 8 * 23);
    // Reads across many refills match the bytes.
    for b in 23..40 {
        assert_eq!(r.read(8).unwrap(), b);
    }
    assert!(r.read(1).is_err());
}
