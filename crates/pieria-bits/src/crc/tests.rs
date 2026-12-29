use super::*;

/// The standard check: each CRC of the ASCII digits "123456789", as the CRC catalogues list it.
#[test]
fn each_crc_gives_its_standard_check_value() {
    assert_eq!(crc32_ieee(b"123456789"), 0xCBF4_3926);
    assert_eq!(crc32_mpeg2(b"123456789"), 0x0376_E6E7);
    // CRC-32/CKSUM's check is 0x765E7680 with the same polynomial, start and reflection, but
    // inverted at the end, which Ogg's isn't.
    assert_eq!(crc32_ogg(0, b"123456789"), !0x765E_7680);
}

#[test]
fn oggs_crc_continues_from_the_bytes_before() {
    let whole = crc32_ogg(0, b"123456789");
    assert_eq!(crc32_ogg(crc32_ogg(0, b"1234"), b"56789"), whole);
    assert_eq!(crc32_ogg(0, b""), 0);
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

#[test]
fn oggs_crc_eight_bytes_at_a_time_matches_a_byte_at_a_time() {
    let data: Vec<u8> = (0..1000u32)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
        .collect();
    let bytewise = |crc: u32, data: &[u8]| {
        data.iter().fold(crc, |crc, &byte| {
            let i = usize::from(((crc >> 24) as u8) ^ byte);
            (crc << 8) ^ MPEG2[i]
        })
    };
    for len in [0, 1, 7, 8, 9, 15, 16, 17, 100, 1000] {
        for start in [0, 0xDEAD_BEEF] {
            assert_eq!(
                crc32_ogg(start, &data[..len]),
                bytewise(start, &data[..len]),
                "{len}"
            );
        }
    }
}

#[test]
fn the_ieee_crc_in_pieces_and_eight_bytes_at_a_time_matches_a_byte_at_a_time() {
    let data: Vec<u8> = (0..1000u32)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
        .collect();
    let bytewise = |data: &[u8]| {
        !data.iter().fold(u32::MAX, |crc, &byte| {
            (crc >> 8) ^ IEEE[usize::from((crc as u8) ^ byte)]
        })
    };
    for len in [0, 1, 7, 8, 9, 15, 16, 17, 100, 1000] {
        assert_eq!(crc32_ieee(&data[..len]), bytewise(&data[..len]), "{len}");
        let (first, second) = data[..len].split_at(len / 3);
        let pieces = crc32_ieee_after(crc32_ieee(first), second);
        assert_eq!(pieces, bytewise(&data[..len]), "{len}");
    }
}
