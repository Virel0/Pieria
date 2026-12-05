use super::*;

/// The CRC computed a bit at a time, as the LFSR of figure 6.1 does.
fn bitwise(data: &[u8]) -> u16 {
    let mut crc = 0u16;
    for &byte in data {
        for i in (0..8).rev() {
            let bit = u16::from((byte >> i) & 1);
            let top = crc >> 15;
            crc <<= 1;
            if top ^ bit == 1 {
                crc ^= 0x8005;
            }
        }
    }
    crc
}

#[test]
fn matches_the_polynomial() {
    let data: Vec<u8> = (0..1000u32).map(|i| (i * 7919 % 251) as u8).collect();
    assert_eq!(crc16(&data), bitwise(&data));
    assert_eq!(crc16(b"123456789"), 0xfee8);
}

#[test]
fn a_crc_appended_checks_to_zero() {
    let mut data = b"some frame bytes".to_vec();
    let crc = crc16(&data);
    data.extend_from_slice(&crc.to_be_bytes());
    assert_eq!(crc16(&data), 0);
}

#[test]
fn five_eighths_as_table_6_34_gives_them() {
    // 44.1 kHz, frmsizecod 1: 70 words, 43 in the first 5/8; 48 kHz, 640 kbit/s: 1280 and 800.
    assert_eq!(first_part(140), 86);
    assert_eq!(first_part(2560), 1600);
    // 32 kHz, 640 kbit/s: 1920 words, 1200.
    assert_eq!(first_part(3840), 2400);
}
