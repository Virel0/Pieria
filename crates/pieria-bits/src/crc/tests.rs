use super::*;

/// The standard check: each CRC of the ASCII digits "123456789", as the CRC catalogues list it.
#[test]
fn each_crc_gives_its_standard_check_value() {
    assert_eq!(crc32_ieee(b"123456789"), 0xCBF4_3926);
    assert_eq!(crc32_mpeg2(b"123456789"), 0x0376_E6E7);
}

#[test]
fn an_empty_input_gives_each_crcs_starting_value() {
    assert_eq!(crc32_ieee(b""), 0);
    assert_eq!(crc32_mpeg2(b""), 0xFFFF_FFFF);
}

#[test]
fn an_mpeg_ts_section_with_its_own_crc_appended_checks_to_zero() {
    // A program association table: one program, number 1, on PID 0x1000.
    let mut section = vec![
        0x00, 0xB0, 0x0D, 0x00, 0x01, 0xC1, 0x00, 0x00, 0x00, 0x01, 0xF0, 0x00,
    ];
    let crc = crc32_mpeg2(&section);
    section.extend_from_slice(&crc.to_be_bytes());
    assert_eq!(crc32_mpeg2(&section), 0);
}

#[test]
fn a_changed_byte_changes_the_crc() {
    assert_ne!(crc32_ieee(b"123456789"), crc32_ieee(b"123456788"));
    assert_ne!(crc32_mpeg2(b"123456789"), crc32_mpeg2(b"023456789"));
}
