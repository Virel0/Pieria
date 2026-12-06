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
    // Layer II at MPEG-2.5's rates, which the decoders measured don't take.
    assert!(matches!(
        Header::parse(&[0xFF, 0xE5, 0x50, 0xC4]),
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

#[test]
fn reads_layers_i_and_ii() {
    // ffmpeg's mp2 encoder: MPEG-1 Layer II, 128 kbit/s, 44.1 kHz, padded or not, mono.
    let h = Header::parse(&[0xFF, 0xFD, 0x80, 0xC4]).unwrap();
    assert_eq!(
        (h.layer, h.bitrate(), h.frame_length(), h.samples()),
        (2, 128_000, 417, 1152)
    );
    let h = Header::parse(&[0xFF, 0xFD, 0x82, 0xC4]).unwrap();
    assert_eq!(h.frame_length(), 418);
    // MPEG-2 Layer II, 64 kbit/s, 24 kHz: 144 bytes per bit a second, as MPEG-1's.
    let h = Header::parse(&[0xFF, 0xF5, 0x84, 0xC4]).unwrap();
    assert_eq!((h.bitrate(), h.frame_length()), (64_000, 384));
    // Layer I, 256 kbit/s, 44.1 kHz: four-byte slots.
    let h = Header::parse(&[0xFF, 0xFF, 0x80, 0xC4]).unwrap();
    assert_eq!((h.layer, h.frame_length(), h.samples()), (1, 276, 384));
}
