use super::*;

/// The identification header ffmpeg's own Vorbis encoder wrote for 44.1 kHz stereo: its short
/// and long blocks are both 2048 samples.
const STEREO: [u8; 30] = [
    0x01, 0x76, 0x6f, 0x72, 0x62, 0x69, 0x73, 0x00, 0x00, 0x00, 0x00, 0x02, 0x44, 0xac, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xbb, 0x01,
];

#[test]
fn reads_an_identification_header() {
    let id = parse_identification(&STEREO).unwrap();
    assert_eq!((id.channels, id.sample_rate), (2, 44_100));
    assert_eq!((id.blocksize_0, id.blocksize_1), (2048, 2048));
    assert_eq!(
        (id.bitrate_maximum, id.bitrate_nominal, id.bitrate_minimum),
        (None, None, None)
    );
}

#[test]
fn reads_bit_rate_hints() {
    let mut h = STEREO;
    h[20..24].copy_from_slice(&128_000u32.to_le_bytes());
    h[24..28].copy_from_slice(&(-1i32).to_le_bytes());
    let id = parse_identification(&h).unwrap();
    assert_eq!(
        (id.bitrate_nominal, id.bitrate_minimum),
        (Some(128_000), None)
    );
}

#[test]
fn refuses_what_the_specification_forbids() {
    let change = |at: usize, value: u8| {
        let mut h = STEREO;
        h[at] = value;
        parse_identification(&h)
    };
    assert!(matches!(change(7, 1), Err(Error::Unsupported { .. })));
    assert!(change(11, 0).is_err(), "no channels");
    assert!(
        change(12, 0).and(change(13, 0)).is_ok(),
        "one byte of the rate"
    );
    assert!(change(28, 0x5B).is_err(), "a short block of 2^11 under 2^5");
    assert!(
        change(28, 0xBC).is_err(),
        "a short block longer than the long"
    );
    assert!(change(28, 0xE6).is_err(), "a long block of 2^14");
    assert!(change(29, 0).is_err(), "no framing bit");
    assert!(change(0, 3).is_err(), "a comment header");
    assert!(parse_identification(&STEREO[..29]).is_err());
}
