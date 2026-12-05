use super::*;

/// An `OpusHead` for stereo: version 1, 312 samples of pre-skip, 44.1 kHz input, -1.5 dB.
const STEREO: [u8; 19] = [
    b'O', b'p', b'u', b's', b'H', b'e', b'a', b'd', 1, 2, 0x38, 0x01, 0x44, 0xAC, 0x00, 0x00, 0x80,
    0xFE, 0,
];

#[test]
fn reads_a_stereo_opus_head() {
    let c = parse_opus_head(&STEREO).unwrap();
    assert_eq!(
        (c.channels, c.pre_skip, c.input_sample_rate),
        (2, 312, 44_100)
    );
    assert_eq!(
        (c.output_gain, c.mapping_family, c.mapping),
        (-384, 0, None)
    );
}

#[test]
fn reads_a_5_1_mapping_table() {
    // Family 1, 6 channels: 4 streams, 2 of them coupled, in Vorbis order.
    let mut head = STEREO.to_vec();
    head[9] = 6;
    head[18] = 1;
    head.extend_from_slice(&[4, 2, 0, 4, 1, 2, 3, 5]);
    let c = parse_opus_head(&head).unwrap();
    let m = c.mapping.unwrap();
    assert_eq!((c.channels, m.streams, m.coupled), (6, 4, 2));
    assert_eq!(m.map, [0, 4, 1, 2, 3, 5]);
}

#[test]
fn reads_the_same_fields_from_dops_big_endian() {
    let dops = [0, 2, 0x01, 0x38, 0x00, 0x00, 0xAC, 0x44, 0xFE, 0x80, 0];
    assert_eq!(parse_dops(&dops), parse_opus_head(&STEREO));
    let mut later = dops;
    later[0] = 1;
    assert!(matches!(parse_dops(&later), Err(Error::Unsupported { .. })));
}

#[test]
fn accepts_minor_versions_and_refuses_major_ones() {
    let mut head = STEREO;
    head[8] = 15;
    assert!(parse_opus_head(&head).is_ok());
    head[8] = 16;
    assert!(matches!(
        parse_opus_head(&head),
        Err(Error::Unsupported { .. })
    ));
}

#[test]
fn refuses_what_the_specification_forbids() {
    let with = |channels: u8, family: u8, table: &[u8]| {
        let mut head = STEREO.to_vec();
        head[9] = channels;
        head[18] = family;
        head.extend_from_slice(table);
        parse_opus_head(&head)
    };
    assert!(with(0, 0, &[]).is_err(), "no channels");
    assert!(with(3, 0, &[]).is_err(), "family 0 above stereo");
    assert!(
        with(9, 1, &[5, 4, 0, 1, 2, 3, 4, 5, 6, 7, 8]).is_err(),
        "family 1 above 8"
    );
    assert!(with(2, 1, &[0, 0, 0, 1]).is_err(), "no streams");
    assert!(
        with(2, 1, &[1, 2, 0, 1]).is_err(),
        "more coupled than streams"
    );
    assert!(
        with(2, 1, &[1, 1, 0, 2]).is_err(),
        "a channel no stream decodes"
    );
    assert!(with(2, 1, &[1, 1, 0, 255]).is_ok(), "255 is silence");
    assert!(with(2, 1, &[1, 1, 0]).is_err(), "table cut short");
    assert!(parse_opus_head(b"OpusTags").is_err());
    for n in 0..STEREO.len() {
        assert!(parse_opus_head(&STEREO[..n]).is_err(), "cut at {n}");
    }
}
