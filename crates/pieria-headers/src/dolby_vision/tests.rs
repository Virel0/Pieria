use super::*;

/// The record Apple's encoder wrote for an HLG stream: version 1.0, profile 8, level 1, an RPU
/// and a base layer, compatibility ID 4, then reserved zeros to 24 bytes.
const APPLE_8_4: [u8; 24] = [
    0x01, 0x00, 0x10, 0x0D, 0x40, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];

#[test]
fn reads_a_configuration_record() {
    let c = parse_config(&APPLE_8_4).unwrap();
    assert_eq!((c.version_major, c.version_minor), (1, 0));
    assert_eq!((c.profile, c.level), (8, 1));
    assert!(c.rpu_present && !c.el_present && c.bl_present);
    assert_eq!((c.bl_signal_compatibility_id, c.md_compression), (4, 0));
    assert_eq!(
        parse_config(&APPLE_8_4[..5]),
        Ok(c),
        "the reserved bytes aren't needed"
    );
}

#[test]
fn reads_each_field_across_its_byte_boundaries() {
    // Profile 7 (0000111), level 33 (100001), all three layers, compatibility ID 6, limited
    // metadata compression.
    let c = parse_config(&[0x03, 0x00, 0x0F, 0x0F, 0x64]).unwrap();
    assert_eq!((c.version_major, c.profile, c.level), (3, 7, 33));
    assert!(c.rpu_present && c.el_present && c.bl_present);
    assert_eq!((c.bl_signal_compatibility_id, c.md_compression), (6, 1));
}

#[test]
fn reads_transport_stream_descriptors() {
    let d = parse_ts_descriptor(&APPLE_8_4[..5]).unwrap();
    assert_eq!((d.profile, d.level, d.dependency_pid), (8, 1, None));
    assert_eq!(d.bl_signal_compatibility_id, 4);

    // An enhancement layer stream whose base layer is on PID 0x1011.
    let d = parse_ts_descriptor(&[0x01, 0x00, 0x0E, 0x16, 0x80, 0x8F, 0x60]).unwrap();
    assert_eq!((d.profile, d.level), (7, 2));
    assert!(d.rpu_present && d.el_present && !d.bl_present);
    assert_eq!(
        (d.dependency_pid, d.bl_signal_compatibility_id),
        (Some(0x1011), 6)
    );
}

#[test]
fn refuses_short_data() {
    for n in 0..5 {
        assert!(parse_config(&APPLE_8_4[..n]).is_err(), "{n} bytes");
        assert!(parse_ts_descriptor(&APPLE_8_4[..n]).is_err(), "{n} bytes");
    }
    assert!(
        parse_ts_descriptor(&[0x01, 0x00, 0x0E, 0x16, 0x80, 0x8F]).is_err(),
        "no ID"
    );
}

#[test]
fn writes_the_record_it_reads() {
    let c = parse_config(&APPLE_8_4).unwrap();
    assert_eq!(write_config(&c), APPLE_8_4);
    let c = parse_config(&[0x03, 0x00, 0x0F, 0x0F, 0x64]).unwrap();
    let written = write_config(&c);
    assert_eq!(written[..5], [0x03, 0x00, 0x0F, 0x0F, 0x64]);
    assert_eq!(parse_config(&written), Ok(c));
}
