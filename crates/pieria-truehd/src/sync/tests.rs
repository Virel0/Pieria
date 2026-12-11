#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use super::*;
use crate::craft::{self, Bits};

/// An access unit with a major sync around a segment of two bits.
fn unit() -> Vec<u8> {
    let mut seg = Bits::default();
    seg.flag(false).flag(true);
    craft::unit(&seg, true)
}

#[test]
fn reads_a_major_sync_and_its_directory() {
    let data = unit();
    let unit = read_unit(&data, None).unwrap();
    assert_eq!(unit.len, data.len());
    let major = unit.major.unwrap();
    assert_eq!(
        (major.sample_rate, major.frame, major.substreams),
        (48_000, 40, 1)
    );
    assert_eq!(unit.start, 4 + 28 + 2);
    assert_eq!(
        unit.entries[0],
        Entry {
            end: data.len(),
            checked: true,
            restart_nonexistent: false,
        }
    );
}

#[test]
fn refuses_failed_checks_and_units_before_a_major_sync() {
    let good = unit();
    let mut nibble = good.clone();
    nibble[0] ^= 0x10;
    assert!(read_unit(&nibble, None).is_err());
    let mut crc = good.clone();
    crc[4 + 20] ^= 1;
    assert!(read_unit(&crc, None).is_err());
    let mut minor = Bits::default();
    minor.flag(false).flag(true);
    let minor = craft::unit(&minor, false);
    assert!(read_unit(&minor, None).is_err());
    assert!(read_unit(&minor, Some(1)).is_ok());
    assert!(matches!(
        read_unit(&good[..10], None),
        Err(Error::Truncated { .. })
    ));
}

#[test]
fn checks_the_crc_before_the_signature_and_the_sync_before_the_length() {
    let good = unit();
    // A flipped signature bit fails the CRC: damage, not a form not observed.
    let mut signature = good.clone();
    signature[4 + 8] ^= 0x01;
    assert!(matches!(
        read_unit(&signature, None),
        Err(Error::Invalid { .. })
    ));
    // A unit whose length runs past the data is cut short only if its sync passes its checks.
    let mut long = good.clone();
    long[0] ^= 0x01;
    assert!(matches!(read_unit(&long, None), Err(Error::Invalid { .. })));
    let mut longer = good.clone();
    longer[0] ^= 0x11;
    assert!(matches!(
        read_unit(&longer, None),
        Err(Error::Truncated { .. })
    ));
}
