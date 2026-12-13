//! Tests of the lossless decoder's parts; `tests/lossless.rs` decodes whole streams.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use super::header::crc16;
use super::header::set::unfold;
use super::{downmix, lossless_data};

#[test]
fn crc16_is_crc_ccitt_from_all_ones() {
    // CRC-16/CCITT-FALSE's check value.
    assert_eq!(crc16(b"123456789"), 0x29B1);
    let mut sealed = b"123456789".to_vec();
    sealed.extend_from_slice(&0x29B1u16.to_be_bytes());
    assert_eq!(crc16(&sealed), 0);
}

#[test]
fn folded_codes_alternate_signs() {
    let values: Vec<i32> = (0..6).map(unfold).collect();
    assert_eq!(values, [0, -1, 1, -2, 2, -3]);
    assert_eq!(unfold(255), -128);
}

#[test]
fn downmix_tables_follow_their_decibels() {
    // D.11's first, last and -3 dB rows, the last as 1/sqrt(2) rather than 10^(-3/20).
    for (code, want) in [(1, 33), (217, 23_170), (241, 32_768)] {
        assert_eq!(downmix::coefficient(0x100 | code).unwrap(), want);
        assert_eq!(downmix::coefficient(code).unwrap(), -want);
    }
    let all: Vec<i64> = (1..=241)
        .map(|c| downmix::coefficient(0x100 | c).unwrap())
        .collect();
    assert!(all.windows(2).all(|w| w[0] < w[1]));
    assert_eq!(downmix::coefficient(0x100).unwrap(), 0);
    assert!(downmix::coefficient(0x100 | 242).is_err());
    // Inverses exist for the scales from -40 dB up, codes 41 to 241.
    assert_eq!(downmix::inverse(0x100 | 41).unwrap(), 6_553_600);
    assert_eq!(downmix::inverse(0x100 | 217).unwrap(), 92_682);
    assert_eq!(downmix::inverse(0x100 | 241).unwrap(), 65_536);
    assert!(downmix::inverse(0x100 | 40).is_err() && downmix::inverse(0x100 | 242).is_err());
}

#[test]
fn finds_no_lossless_data_in_a_core_alone() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/files/stereo-48k.dts");
    let data = std::fs::read(path).unwrap();
    assert!(pieria_headers::dts::parse_core(&data).is_ok());
    assert_eq!(lossless_data(&data).unwrap(), None);
}
