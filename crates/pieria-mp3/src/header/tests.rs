use super::*;

#[test]
fn reads_a_lame_header() {
    // MPEG-1, layer III, no CRC, 64 kbit/s, 44.1 kHz, padded, joint stereo, mid/side.
    let h = Header::parse(&[0xFF, 0xFB, 0x52, 0x64]).unwrap();
    assert_eq!(h.version, Version::Mpeg1);
    assert!(!h.crc);
    assert_eq!(h.bitrate(), 64_000);
    assert_eq!(h.sample_rate(), 44100);
    assert!(h.padding);
    assert_eq!((h.mode, h.mode_extension), (1, 2));
    assert_eq!(h.frame_length(), 209);
    assert_eq!((h.channels(), h.granules(), h.side_length()), (2, 2, 32));
}

#[test]
fn frame_lengths_follow_the_bit_rate() {
    // Lengths LAME's frames had (mp3-layout.md).
    for (bytes, length) in [
        ([0xFF, 0xF3, 0x18, 0xC4], 36),  // MPEG-2, 8 kbit/s, 16 kHz
        ([0xFF, 0xE3, 0x18, 0xC4], 72),  // MPEG-2.5, 8 kbit/s, 8 kHz
        ([0xFF, 0xFB, 0xE4, 0xC4], 960), // MPEG-1, 320 kbit/s, 48 kHz
        ([0xFF, 0xFB, 0xE2, 0xC4], 1045),
    ] {
        assert_eq!(Header::parse(&bytes).unwrap().frame_length(), length);
    }
}

#[test]
fn refuses_what_it_does_not_decode() {
    assert!(matches!(
        Header::parse(&[0xFF, 0xFD, 0x50, 0xC4]),
        Err(Error::Unsupported { .. })
    ));
    assert!(matches!(
        Header::parse(&[0xFF, 0xFB, 0x00, 0xC4]),
        Err(Error::Unsupported { .. })
    ));
    assert!(Header::parse(&[0xFF, 0xFB, 0xF0, 0xC4]).is_err());
    assert!(Header::parse(&[0xFF, 0xFB, 0x5C, 0xC4]).is_err());
    assert!(Header::parse(&[0xFF, 0xEB, 0x50, 0xC4]).is_err());
    assert!(Header::parse(&[0xFF, 0xFB]).is_err());
}
