use super::*;

#[test]
fn writes_the_header_ffmpeg_writes() {
    // AAC LC, 48 kHz, stereo; ffmpeg's chunk starts with this header for a 91-byte frame.
    let header = Header::new(&[0x11, 0x90]).unwrap();
    assert_eq!(
        header.for_frame(84).unwrap(),
        [0xFF, 0xF1, 0x4C, 0x80, 0x0B, 0x7F, 0xFC]
    );
    let read = aac::parse_adts(&header.for_frame(84).unwrap()).unwrap();
    assert_eq!(
        (
            read.object_type,
            read.sample_rate,
            read.channels,
            read.frame_length
        ),
        (2, 48_000, Some(2), 91)
    );
}

#[test]
fn he_aac_gets_its_core_type_and_rate() {
    // Apple's HE-AAC in MP4: LC at 24 kHz, SBR to 48 kHz. ffmpeg's header: fff15880….
    let header = Header::new(&[0x13, 0x10, 0x56, 0xE5, 0x98]).unwrap();
    assert_eq!(
        &header.for_frame(0x100 - 7).unwrap()[..4],
        &[0xFF, 0xF1, 0x58, 0x80]
    );
}

#[test]
fn every_length_up_to_the_largest_reads_back() {
    let header = Header::new(&[0x12, 0x10]).unwrap(); // 44.1 kHz stereo
    for raw in [0, 1, 255, 256, 1_000, 8_184] {
        let read = aac::parse_adts(&header.for_frame(raw).unwrap()).unwrap();
        assert_eq!(read.frame_length, raw + SIZE);
        assert_eq!(read.sample_rate, 44_100);
    }
    assert!(header.for_frame(8_185).is_err());
    assert!(header.for_frame(usize::MAX).is_err());
}

#[test]
fn refuses_configs_an_adts_header_cant_describe() {
    for config in [
        &[0x11, 0x80][..],   // a program configuration follows: channel configuration 0
        &[0xF8, 0xE6, 0x40], // AAC ELD, object type 39
        &[0x2E, 0x10],       // AAC LD, object type 23
        &[0x11, 0xE0],       // channel configuration 12, ffmpeg's 7.1
        &[],
    ] {
        assert!(Header::new(config).is_err(), "{config:02x?}");
    }
}
