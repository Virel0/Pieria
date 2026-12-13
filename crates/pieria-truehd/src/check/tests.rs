#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use super::*;

/// The description's algorithm for the segment CRC, a bit at a time (section 4.6.7), with its
/// polynomial and start as parameters.
fn by_bits(data: &[u8], poly: u32, width: u32, init: u32) -> u32 {
    let mut crc = init;
    for byte in data {
        for i in (0..8).rev() {
            crc = (crc << 1) | u32::from((byte >> i) & 1);
            if crc & (1 << width) != 0 {
                crc ^= poly;
            }
        }
    }
    crc
}

/// Bytes that look random enough.
fn bytes(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i * 7919 % 251) as u8 ^ 0x5A).collect()
}

#[test]
fn segment_crc_is_the_descriptions_algorithm() {
    for n in [0, 1, 2, 17, 300] {
        let data = bytes(n);
        let (crc, parity) = segment_checks(&data);
        assert_eq!(u32::from(crc), by_bits(&data, 0x163, 8, 0xA2), "{n}");
        assert_eq!(parity, data.iter().fold(0xA9, |p, b| p ^ b));
    }
}

#[test]
fn major_sync_and_restart_crcs_divide_by_their_polynomials() {
    let data = bytes(26);
    assert_eq!(
        u32::from(major_sync_crc(&data)),
        by_bits(&data, 0x1_002D, 16, 0)
    );
    assert_eq!(
        u32::from(restart_crc(&data, 0, 26 * 8)),
        by_bits(&data, 0x11D, 8, 0)
    );
    // From a bit inside a byte: the same as the bits moved to the start.
    let shifted: Vec<u8> = data.windows(2).map(|w| (w[0] << 3) | (w[1] >> 5)).collect();
    assert_eq!(
        restart_crc(&data, 3, 3 + 25 * 8),
        restart_crc(&shifted, 0, 25 * 8)
    );
}

#[test]
fn check_nibble_folds_every_nibble() {
    assert_eq!(nibbles(&[0x12, 0x34]), 0x04);
}

#[test]
fn lossless_check_rotates_each_channel_by_its_number() {
    let mut check = LosslessCheck::default();
    check.add(0, &[0x12_3456]);
    assert_eq!(check.value(), 0x12 ^ 0x34 ^ 0x56);
    let mut check = LosslessCheck::default();
    // 0x800001 rotated left by 1 within 24 bits is 0x000003.
    check.add(1, &[0x80_0001_u32.cast_signed()]);
    assert_eq!(check.value(), 0x03);
    let mut check = LosslessCheck::default();
    check.add(2, &[-1, 0x00_0001]);
    // −1's 24 bits rotate to themselves and 1 to 4; their exclusive-or, 0xFFFFFB, folds to
    // 0xFF ^ 0xFF ^ 0xFB.
    assert_eq!(check.value(), 0xFB);
}

#[test]
fn segment_checks_take_eight_bytes_at_a_time_as_one() {
    // Every length from none to five words and a few bytes, so that each count of bytes left
    // after the words is met.
    for n in 0..=44 {
        let data = bytes(n);
        let (crc, parity) = segment_checks(&data);
        assert_eq!(u32::from(crc), by_bits(&data, 0x163, 8, 0xA2), "{n}");
        assert_eq!(parity, data.iter().fold(0xA9, |p, b| p ^ b), "{n}");
    }
}
