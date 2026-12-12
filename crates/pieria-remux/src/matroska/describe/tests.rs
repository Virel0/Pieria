use pieria_mp4::{EntryKind, ExtraAtom, FourCc, TimeRun};

use super::*;

fn audio_entry(format: &[u8; 4], atoms: &[(&[u8; 4], &[u8])]) -> Entry {
    Entry {
        format: FourCc(*format),
        data_reference_index: 1,
        kind: EntryKind::Audio {
            channels: 2,
            sample_size: 16,
            sample_rate: 48_000,
        },
        extra: atoms
            .iter()
            .map(|(kind, data)| ExtraAtom {
                kind: FourCc(**kind),
                data: data.to_vec(),
            })
            .collect(),
    }
}

fn runs(list: &[(u32, u32)]) -> Vec<TimeRun> {
    list.iter()
        .map(|&(count, duration)| TimeRun { count, duration })
        .collect()
}

#[test]
fn opus_head_holds_dops_fields_little_endian() {
    // dOps: version 0, 2 channels, pre-skip 312, 48 kHz, gain 0, family 0.
    let dops = [0, 2, 0x01, 0x38, 0, 0, 0xBB, 0x80, 0, 0, 0];
    let (id, private) = codec(
        &audio_entry(b"Opus", &[(b"dOps", &dops)]),
        &Codec::Opus,
        &[],
    )
    .unwrap();
    assert_eq!(id, "A_OPUS");
    let head = [
        b"OpusHead".as_slice(),
        &[1, 2, 0x38, 0x01, 0x80, 0xBB, 0, 0, 0, 0, 0],
    ]
    .concat();
    assert_eq!(private, head);
    // Family 1 brings its mapping table.
    let dops = [
        0, 6, 0, 0, 0, 0, 0xBB, 0x80, 0, 0, 1, 4, 2, 0, 4, 1, 2, 3, 5,
    ];
    let (_, private) = codec(
        &audio_entry(b"Opus", &[(b"dOps", &dops)]),
        &Codec::Opus,
        &[],
    )
    .unwrap();
    assert_eq!(&private[18..], &[1, 4, 2, 0, 4, 1, 2, 3, 5]);
}

#[test]
fn flac_and_alac_records_lose_their_box_headers() {
    let blocks = [0x80, 0, 0, 2, 0xAA, 0xBB];
    let dfla = [[0, 0, 0, 0].as_slice(), &blocks].concat();
    let (id, private) = codec(
        &audio_entry(b"fLaC", &[(b"dfLa", &dfla)]),
        &Codec::Flac,
        &[],
    )
    .unwrap();
    assert_eq!(
        (id, private.as_slice()),
        ("A_FLAC", [b"fLaC".as_slice(), &blocks].concat().as_slice())
    );
    let alac = [[0, 0, 0, 0].as_slice(), &[7; 24]].concat();
    let (id, private) = codec(
        &audio_entry(b"alac", &[(b"alac", &alac)]),
        &Codec::Alac,
        &[],
    )
    .unwrap();
    assert_eq!((id, private), ("A_ALAC", vec![7; 24]));
    // A box of another version isn't read.
    let newer = [[1, 0, 0, 0].as_slice(), &[7; 24]].concat();
    assert!(
        codec(
            &audio_entry(b"alac", &[(b"alac", &newer)]),
            &Codec::Alac,
            &[]
        )
        .is_err()
    );
}

#[test]
fn mpeg_audio_is_named_by_its_layer() {
    // Sync, MPEG-1, then layer bits 01 (III), 10 (II), 11 (I).
    assert_eq!(mpeg_audio(&[0xFF, 0xFB, 0x90, 0x00]).unwrap(), "A_MPEG/L3");
    assert_eq!(mpeg_audio(&[0xFF, 0xFD, 0x90, 0x00]).unwrap(), "A_MPEG/L2");
    assert_eq!(mpeg_audio(&[0xFF, 0xFF, 0x90, 0x00]).unwrap(), "A_MPEG/L1");
    assert!(mpeg_audio(&[0xFF, 0xF9]).is_err(), "a reserved layer");
    assert!(mpeg_audio(&[0x49, 0x44]).is_err(), "no frame header");
    assert!(mpeg_audio(&[]).is_err());
}

#[test]
fn codecs_without_their_record_or_a_mapping_are_refused() {
    let none = audio_entry(b"mp4a", &[]);
    for c in [
        Codec::H264,
        Codec::Hevc,
        Codec::Av1,
        Codec::Aac,
        Codec::Opus,
        Codec::Flac,
    ] {
        assert!(
            matches!(codec_of(&none, &c), Err(Error::Unsupported { .. })),
            "{c:?}"
        );
    }
    for c in [Codec::Pcm, Codec::MovText, Codec::Vp9, Codec::DtsUhd] {
        assert!(
            matches!(codec_of(&none, &c), Err(Error::Unsupported { .. })),
            "{c:?}"
        );
    }
    assert_eq!(codec_of(&none, &Codec::Eac3).unwrap(), "A_EAC3");
}

fn codec_of(entry: &Entry, of: &Codec) -> Result<&'static str, Error> {
    codec(entry, of, &[]).map(|(id, _)| id)
}

#[test]
fn languages_take_matroskas_bibliographic_form() {
    assert_eq!(bibliographic("deu"), Some("ger"));
    assert_eq!(bibliographic("zho"), Some("chi"));
    assert_eq!(bibliographic("eng"), None);
    // Each pair as the Library of Congress lists them, one row each.
    assert!(BIBLIOGRAPHIC.windows(2).all(|w| w[0].0 < w[1].0));
}

#[test]
fn the_commonest_duration_is_an_audio_frame() {
    // AAC with a short first and last frame and a muxer's rounding in between.
    let times = runs(&[
        (1, 1024),
        (1, 1016),
        (40, 1024),
        (1, 1040),
        (20, 1024),
        (1, 528),
    ]);
    assert_eq!(commonest(&times), Some(1024));
    assert_eq!(commonest(&runs(&[(1, 0)])), None);
    assert_eq!(commonest(&[]), None);
}

#[test]
fn a_video_frame_lasts_its_tables_average() {
    // 12 frames a second in 16 kHz ticks, 1333.3 each, stored as ffmpeg rounds them.
    let times = runs(&[
        (2, 1328),
        (1, 1344),
        (2, 1328),
        (1, 1344),
        (4, 1328),
        (2, 1344),
    ]);
    let total: u64 = times
        .iter()
        .map(|r| u64::from(r.count) * u64::from(r.duration))
        .sum();
    assert_eq!(total, 16_000);
    assert_eq!(average(&times, 16_000), Some(83_333_333));
    assert_eq!(average(&[], 16_000), None);
    assert_eq!(ns_rounded(1024, 48_000), 21_333_333);
    assert_eq!(ns_rounded(481, 22_050), 21_814_059);
}
