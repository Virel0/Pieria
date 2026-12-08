#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use super::*;
use crate::test_bits::pack;

/// An AudioSpecificConfig's fields: AAC LC at 48000 Hz (index 3), stereo, its 3 bits clear.
const LC_48K_STEREO: [(u64, u32); 4] = [(2, 5), (3, 4), (2, 4), (0, 3)];

/// A version 0 StreamMuxConfig, as ffmpeg's LATM muxer writes it, around `asc`: one subframe,
/// program and layer, frame length type 0, buffer fullness 0xFF, no other data, no CRC.
fn config_v0(asc: &[(u64, u32)]) -> Vec<(u64, u32)> {
    let mut f = vec![(0, 1), (1, 1), (0, 6), (0, 4), (0, 3)];
    f.extend_from_slice(asc);
    f.extend([(0, 3), (0xFF, 8), (0, 1), (0, 1)]);
    f
}

/// An element carrying `config`, then a payload of `payload` bytes counting from 1, its
/// length written as `declared`, then `after` bits of ones.
fn element(config: &[(u64, u32)], payload: usize, declared: usize, after: u32) -> Vec<u8> {
    let mut f = vec![(0, 1)];
    f.extend_from_slice(config);
    let mut left = declared;
    while left >= 255 {
        f.push((255, 8));
        left -= 255;
    }
    f.push((left as u64, 8));
    f.extend((1..=payload).map(|b| ((b % 256) as u64, 8)));
    f.extend((0..after).map(|_| (1, 1)));
    pack(&f)
}

#[test]
fn reads_a_loas_frame() {
    // The sync word 0x2B7 and a length of 3.
    let data = [0x56, 0xE0, 0x03, 1, 2, 3, 9];
    let f = parse_loas(&data).unwrap();
    assert_eq!((f.element, f.len), (&[1u8, 2, 3][..], 6));
    assert!(matches!(
        parse_loas(&data[..5]),
        Err(Error::Truncated { .. })
    ));
    assert!(matches!(
        parse_loas(&data[..2]),
        Err(Error::Truncated { .. })
    ));
    assert!(parse_loas(&[0x56, 0xC0, 0]).is_err(), "another sync word");
}

#[test]
fn reads_ffmpegs_version_0_config_and_shifts_the_payload() {
    let data = element(&config_v0(&LC_48K_STEREO), 300, 300, 0);
    let mut d = Demuxer::new();
    let payload = d.element(&data, true).unwrap().data.to_vec();
    // The payload starts at bit 46 + 16 (300 is 255 and 45): shifted to start a byte.
    assert_eq!(payload[..3], [1, 2, 3]);
    assert_eq!(payload[299], 44, "the 300th byte, 300 % 256");
    // With the 3 bits padding the element to a byte, which ffmpeg's decoder gets too.
    assert_eq!(payload.len(), 301);
    let c = d.config().unwrap();
    assert_eq!((c.version, c.frame_length), (0, None));
    assert_eq!(
        (c.audio.object_type, c.audio.sample_rate, c.audio.channels),
        (2, 48_000, Some(2))
    );
    assert_eq!(c.audio.sbr, None);
    // The next element uses the same config.
    let same = pack(&[(1, 1), (2, 8), (0xAB, 8), (0xCD, 8)]);
    assert_eq!(d.element(&same, true).unwrap().data, [0xAB, 0xCD, 0]);
}

#[test]
fn an_element_needs_a_config() {
    let same = pack(&[(1, 1), (1, 8), (0xAB, 8)]);
    assert!(Demuxer::new().element(&same, true).is_err());
    let config = config_v0(&LC_48K_STEREO);
    let given = parse_stream_mux_config(&pack(&config)).unwrap();
    let mut d = Demuxer::with_config(given);
    assert_eq!(d.element(&same, true).unwrap().data, [0xAB, 0]);
    // Out of band: no bit saying whether the config is there.
    let bare = pack(&[(1, 8), (0xCD, 8)]);
    assert_eq!(d.element(&bare, false).unwrap().data, [0xCD]);
}

#[test]
fn the_payload_runs_to_the_elements_end_within_256_bits() {
    let config = config_v0(&LC_48K_STEREO);
    // Declared one byte short: the decoder still gets the whole frame, as ffmpeg's does.
    let data = element(&config, 20, 19, 0);
    let payload = Demuxer::new().element(&data, true).unwrap().data.to_vec();
    assert_eq!(payload[..20], (1..=20).collect::<Vec<u8>>()[..]);
    // 256 bits after the declared payload, counting the padding to a byte, are allowed: out
    // of band, with no config bits, the payload ends on a byte.
    let given = parse_stream_mux_config(&pack(&config)).unwrap();
    let bare = |after: usize| {
        let mut f = vec![(20, 8)];
        f.extend((1..=20).map(|b| (b, 8)));
        f.extend((0..after).map(|_| (1, 1)));
        pack(&f)
    };
    assert!(
        Demuxer::with_config(given)
            .element(&bare(256), false)
            .is_ok()
    );
    assert!(
        Demuxer::with_config(given)
            .element(&bare(257), false)
            .is_err()
    );
    // A payload declared longer than the element.
    let data = element(&config, 20, 21, 0);
    assert!(Demuxer::new().element(&data, true).is_err());
}

#[test]
fn reads_version_1_with_padded_config_other_data_and_crc() {
    let mut f = vec![(1, 1), (0, 1), (1, 2), (0x1234, 16)];
    f.extend([(1, 1), (0, 6), (0, 4), (0, 3)]);
    // The config's length, 16 bits plus 5 of padding.
    f.extend([(0, 2), (21, 8)]);
    f.extend_from_slice(&LC_48K_STEREO);
    f.extend([(0, 5), (0, 3), (0xFF, 8)]);
    // Other data, 16 bits, and a CRC.
    f.extend([(1, 1), (0, 2), (16, 8), (1, 1), (0xA5, 8)]);
    let data = element(&f, 5, 5, 16);
    let mut d = Demuxer::new();
    assert_eq!(d.element(&data, true).unwrap().data[..5], [1, 2, 3, 4, 5]);
    let c = d.config().unwrap();
    assert_eq!((c.version, c.audio.sample_rate), (1, 48_000));
}

#[test]
fn version_0_has_no_extension_after_its_config() {
    // The SBR extension after the config: version 0 reads it as the frame length type, 2.
    let mut asc = LC_48K_STEREO.to_vec();
    asc.extend([(0x2B7, 11), (5, 5), (1, 1), (3, 4)]);
    let mut f = vec![(0, 1), (1, 1), (0, 6), (0, 4), (0, 3)];
    f.extend(asc.iter().copied());
    f.extend([(0, 3), (0xFF, 8), (0, 1), (0, 1)]);
    let data = element(&f, 4, 4, 0);
    assert!(matches!(
        Demuxer::new().element(&data, true),
        Err(Error::Unsupported { .. })
    ));
    // Version 1 reads it within the config's length: SBR signalled absent.
    let mut asc = LC_48K_STEREO.to_vec();
    asc.extend([(0x2B7, 11), (5, 5), (0, 1)]);
    let mut f = vec![
        (1, 1),
        (0, 1),
        (0, 2),
        (0xFF, 8),
        (1, 1),
        (0, 6),
        (0, 4),
        (0, 3),
    ];
    f.extend([(0, 2), (33, 8)]);
    f.extend(asc);
    f.extend([(0, 3), (0xFF, 8), (0, 1), (0, 1)]);
    let mut d = Demuxer::new();
    d.element(&element(&f, 4, 4, 0), true).unwrap();
    assert_eq!(d.config().unwrap().audio.sbr, Some(false));
}

#[test]
fn reads_the_first_of_several_subframes() {
    let mut config = config_v0(&LC_48K_STEREO);
    config[2] = (1, 6);
    // A second subframe of 28 bytes and its length: within 256 bits of the first's end.
    let mut f = vec![(0, 1)];
    f.extend(config.iter().copied());
    f.push((4, 8));
    f.extend([(1, 8), (2, 8), (3, 8), (4, 8), (28, 8)]);
    f.extend((0..28).map(|_| (9, 8)));
    let mut d = Demuxer::new();
    assert_eq!(d.element(&pack(&f), true).unwrap().data[..4], [1, 2, 3, 4]);
    // A second of 32 bytes is too long.
    let at = f.len() - 29;
    f[at] = (32, 8);
    f.extend((0..4).map(|_| (9, 8)));
    assert!(d.element(&pack(&f), true).is_err());
}

#[test]
fn refuses_what_ffmpeg_refuses() {
    let base = config_v0(&LC_48K_STEREO);
    let with = |at: usize, field: (u64, u32)| {
        let mut f = base.clone();
        f[at] = field;
        pack(&f)
    };
    for (what, data) in [
        ("programs", with(3, (1, 4))),
        ("layers", with(4, (1, 3))),
        ("frame length type 2", with(9, (2, 3))),
    ] {
        assert!(
            matches!(
                parse_stream_mux_config(&data),
                Err(Error::Unsupported { .. })
            ),
            "{what}"
        );
    }
    let version_a = pack(&[(1, 1), (1, 1), (0, 8)]);
    assert!(parse_stream_mux_config(&version_a).is_err());
    // A config that doesn't read leaves the one in force.
    let mut d = Demuxer::with_config(parse_stream_mux_config(&pack(&base)).unwrap());
    let mut bad = vec![(0, 1)];
    bad.extend(base.iter().copied());
    bad[4] = (1, 4);
    assert!(d.element(&pack(&bad), true).is_err());
    assert_eq!(
        d.config().map(|c| c.audio.sample_rate),
        Some(48_000),
        "the config in force stays"
    );
}

#[test]
fn frame_length_type_1_gives_the_payloads_length() {
    let mut f = base_fixed(10);
    f.extend((1..=12).map(|b| (b, 8)));
    let mut d = Demuxer::new();
    let payload = d.element(&pack(&f), true).unwrap().data;
    assert_eq!(payload[..12], [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]);
    assert_eq!(d.config().unwrap().frame_length, Some(10));
}

/// An element whose config has frame length type 1 with a frame length of `bytes`.
fn base_fixed(bytes: u64) -> Vec<(u64, u32)> {
    let mut f = vec![(0, 1), (0, 1), (1, 1), (0, 6), (0, 4), (0, 3)];
    f.extend_from_slice(&LC_48K_STEREO);
    f.extend([(1, 3), (bytes, 9), (0, 1), (0, 1)]);
    f
}

#[test]
fn hostile_lengths_stay_within_the_element() {
    // A config length far past the element, and a payload length of 255s to its end.
    let f = [
        (1, 1),
        (0, 1),
        (0, 2),
        (0, 8),
        (1, 1),
        (0, 6),
        (0, 4),
        (0, 3),
        (3, 2),
    ];
    let mut data = pack(&f);
    data.extend([0xFF; 4]);
    assert!(Demuxer::new().element(&data, true).is_err());
    let mut data = pack(&[(1, 1)]);
    data.extend([0xFF; 64]);
    let config = parse_stream_mux_config(&pack(&config_v0(&LC_48K_STEREO))).unwrap();
    assert!(Demuxer::with_config(config).element(&data, true).is_err());
}

#[test]
fn finds_frames_and_the_first_config() {
    let config = element(&config_v0(&LC_48K_STEREO), 4, 4, 0);
    let same = pack(&[(1, 1), (1, 8), (7, 8)]);
    let mut data = vec![0x00, 0x56];
    for e in [&same, &config, &same] {
        data.extend([0x56, 0xE0, e.len() as u8]);
        data.extend_from_slice(e);
    }
    data.extend([0x56, 0xE0, 9, 1]);
    let elements: Vec<&[u8]> = loas_elements(&data).collect();
    assert_eq!(elements, [&same[..], &config[..], &same[..]]);
    let found = stream_config(elements).unwrap();
    assert_eq!(found.audio.sample_rate, 48_000);
    assert!(stream_config([&same[..]]).is_none());
    // A config damaged in the first element: the one the later elements repeat is the stream's.
    let mut asc = LC_48K_STEREO;
    asc[1] = (4, 4);
    let damaged = element(&config_v0(&asc), 4, 4, 0);
    let found = stream_config([&damaged[..], &config[..], &config[..]]).unwrap();
    assert_eq!(found.audio.sample_rate, 48_000);
    assert_eq!(
        stream_config([&damaged[..]]).unwrap().audio.sample_rate,
        44_100
    );
}

#[test]
fn finds_the_config_in_a_wave_format() {
    let mut private = vec![
        0x02, 0x16, 2, 0, 0x80, 0xBB, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0,
    ];
    private.extend([0x11, 0x90]);
    assert_eq!(wave_format_config(&private), Some(&[0x11u8, 0x90][..]));
    private[0] = 0xFF;
    assert_eq!(wave_format_config(&private), None);
    assert_eq!(wave_format_config(&private[..10]), None);
}

#[test]
fn a_sync_word_in_damage_is_stepped_over() {
    let config = element(&config_v0(&LC_48K_STEREO), 4, 4, 0);
    let loas = |e: &[u8]| [&[0x56, 0xE0, e.len() as u8][..], e].concat();
    // A sync word whose length runs past the end, then frames.
    let data = [&[0x56, 0xFF, 0xFF][..], &loas(&config), &loas(&config)].concat();
    assert_eq!(loas_elements(&data).count(), 2);
    // A sync word whose frame isn't followed by another: stepped over, not taken.
    let mut false_sync = vec![0x56, 0xE0, 0x02, 0x00, 0x00, 0x11];
    false_sync.extend(loas(&config));
    false_sync.extend(loas(&config));
    let found: Vec<&[u8]> = loas_elements(&false_sync).collect();
    assert_eq!(found, [&config[..], &config[..]]);
    // Without the end, a frame waits for the sync word after it; in sync, it doesn't.
    let one = loas(&config);
    assert_eq!(scan_loas(&one, false, false), Scan::More { skipped: 0 });
    assert!(matches!(
        scan_loas(&one, true, false),
        Scan::Frame { skipped: 0, .. }
    ));
    assert!(matches!(
        scan_loas(&one, false, true),
        Scan::Frame { skipped: 0, .. }
    ));
}
