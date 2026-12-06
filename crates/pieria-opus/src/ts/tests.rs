#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use pieria_core::Error;

use super::{AccessUnit, config};

#[test]
fn reads_a_control_header_with_its_trims() {
    // As ffmpeg writes a stream's first access unit: a start trim of 312, and a size of 464
    // as 255 and 209.
    let mut data = vec![0x7F, 0xF0, 0xFF, 209, 0x01, 0x38];
    data.extend(vec![0xAB; 464]);
    data.push(0x7F);
    let au = AccessUnit::parse(&data).unwrap();
    assert_eq!(au.packet, 6..470);
    assert_eq!((au.start_trim, au.end_trim), (Some(312), None));
    assert_eq!(au.len(), 470);
    // An end trim, and an extension of two bytes read past.
    let data = [0x7F, 0xEC, 3, 0xE2, 0x88, 2, 9, 9, 1, 2, 3];
    let au = AccessUnit::parse(&data).unwrap();
    assert_eq!(
        (au.packet, au.start_trim, au.end_trim),
        (8..11, None, Some(0x288))
    );
    // Nothing to read is no packet at all.
    assert!(AccessUnit::parse(&[0x7F, 0xE0, 0]).unwrap().is_empty());
}

#[test]
fn refuses_a_header_without_its_prefix_or_cut_short() {
    assert!(matches!(
        AccessUnit::parse(&[0x7F, 0xC0, 1, 0]),
        Err(Error::Invalid { .. })
    ));
    for short in [
        &[][..],
        &[0x7F],
        &[0x7F, 0xE0],
        &[0x7F, 0xE0, 0xFF],
        &[0x7F, 0xF0, 1, 0x01],
        &[0x7F, 0xE0, 2, 0],
    ] {
        assert!(
            matches!(AccessUnit::parse(short), Err(Error::Truncated { .. })),
            "{short:?}"
        );
    }
}

#[test]
fn knows_the_channel_codes_ffmpeg_writes() {
    let stereo = config(2).unwrap();
    assert_eq!(
        (stereo.channels, stereo.mapping_family, stereo.mapping),
        (2, 0, None)
    );
    let surround = config(6).unwrap();
    let mapping = surround.mapping.unwrap();
    assert_eq!(surround.mapping_family, 1);
    assert_eq!((mapping.streams, mapping.coupled), (4, 2));
    assert_eq!(mapping.map, [0, 4, 1, 2, 3, 5]);
    for code in [0, 7, 9, 0x80, 0x82, 0xFF] {
        assert!(
            matches!(config(code), Err(Error::Unsupported { .. })),
            "{code}"
        );
    }
    // Every supported code makes a decoder.
    for code in [1, 2, 3, 4, 5, 6, 8] {
        let decoder = crate::StreamDecoder::new(&config(code).unwrap()).unwrap();
        assert_eq!(decoder.channels(), usize::from(code));
    }
}
