use super::*;

/// The CRCs computed a bit at a time, straight from the polynomials.
fn bitwise(data: &[u8], width: u32, poly: u32) -> u32 {
    let top = 1u32 << (width - 1);
    let mask = (1u32 << width) - 1;
    let mut crc = 0u32;
    for &byte in data {
        crc ^= u32::from(byte) << (width - 8);
        for _ in 0..8 {
            crc = if crc & top != 0 {
                (crc << 1) ^ poly
            } else {
                crc << 1
            };
            crc &= mask;
        }
    }
    crc
}

#[test]
fn the_check_values_of_these_crcs() {
    // The usual check input; CRC-8 with polynomial 0x07 gives 0xF4, and CRC-16 with 0x8005,
    // unreflected from zero, 0xFEE8.
    assert_eq!(crc8(b"123456789"), 0xF4);
    assert_eq!(crc16(b"123456789"), 0xFEE8);
}

#[test]
fn the_tables_agree_with_the_polynomials_bit_by_bit() {
    let data: Vec<u8> = (0..300u32).map(|i| (i * 131 + (i >> 2)) as u8).collect();
    for len in 0..data.len() {
        let part = &data[..len];
        assert_eq!(u32::from(crc8(part)), bitwise(part, 8, 0x07), "{len}");
        assert_eq!(u32::from(crc16(part)), bitwise(part, 16, 0x8005), "{len}");
    }
}

#[test]
fn a_frame_header_from_rfc_9639s_first_example() {
    // RFC 9639, D.1.4: the header from 0x2a to 0x2f, then its CRC, 0xbf.
    assert_eq!(crc8(&[0xff, 0xf8, 0x69, 0x18, 0x00, 0x00]), 0xbf);
}
