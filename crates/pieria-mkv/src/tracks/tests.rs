use super::*;
use crate::testing::{el, master, text, uint as u};

/// A track entry with a number, a type and a codec, plus `more`.
fn entry_with(number: u64, kind: u64, codec: &str, more: &[Vec<u8>]) -> Vec<u8> {
    let mut children = vec![
        u(ids::TRACK_NUMBER, number),
        u(ids::TRACK_TYPE, kind),
        text(ids::CODEC_ID, codec),
    ];
    children.extend_from_slice(more);
    master(ids::TRACK_ENTRY, &children)
}

#[test]
fn reads_a_subtitle_track_with_its_flags_and_language() {
    let body = entry_with(
        3,
        17,
        "S_TEXT/ASS",
        &[
            u(ids::TRACK_UID, 77),
            text(ids::NAME, "Signs & Songs"),
            text(ids::LANGUAGE, "jpn"),
            u(ids::FLAG_DEFAULT, 0),
            u(ids::FLAG_FORCED, 1),
            u(ids::FLAG_HEARING_IMPAIRED, 0),
            el(ids::CODEC_PRIVATE, b"[Script Info]"),
        ],
    );
    let tracks = parse(&body, 0, &Limits::default()).unwrap();
    let t = &tracks[0];
    assert_eq!(
        (t.number, t.uid, t.kind),
        (3, Some(77), TrackKind::Subtitle)
    );
    assert_eq!(t.codec_id, "S_TEXT/ASS");
    assert_eq!(t.name.as_deref(), Some("Signs & Songs"));
    assert_eq!(t.language, "jpn");
    assert_eq!((t.enabled, t.default, t.forced), (true, false, true));
    assert_eq!((t.hearing_impaired, t.commentary), (Some(false), None));
    assert_eq!(t.codec_private, b"[Script Info]");
}

#[test]
fn the_language_is_english_unless_said_and_bcp47_wins_whatever_the_order() {
    let plain = parse(&entry_with(1, 2, "A_OPUS", &[]), 0, &Limits::default()).unwrap();
    assert_eq!(plain[0].language, "eng");
    let both = entry_with(
        1,
        2,
        "A_OPUS",
        &[
            text(ids::LANGUAGE_BCP47, "pt-BR"),
            text(ids::LANGUAGE, "por"),
        ],
    );
    assert_eq!(
        parse(&both, 0, &Limits::default()).unwrap()[0].language,
        "pt-BR"
    );
}

#[test]
fn reads_compression_encryption_and_dolby_visions_block_addition() {
    let encodings = master(
        ids::CONTENT_ENCODINGS,
        &[
            master(
                ids::CONTENT_ENCODING,
                &[master(
                    ids::CONTENT_COMPRESSION,
                    &[
                        u(ids::CONTENT_COMP_ALGO, 3),
                        el(ids::CONTENT_COMP_SETTINGS, &[0, 0, 1]),
                    ],
                )],
            ),
            master(ids::CONTENT_ENCODING, &[u(ids::CONTENT_ENCODING_TYPE, 1)]),
        ],
    );
    let dovi = master(
        ids::BLOCK_ADDITION_MAPPING,
        &[
            u(
                ids::BLOCK_ADD_ID_TYPE,
                u64::from(u32::from_be_bytes(*b"dvcC")),
            ),
            el(ids::BLOCK_ADD_ID_EXTRA_DATA, &[1, 0, 0x10]),
        ],
    );
    let body = entry_with(1, 1, "V_MPEGH/ISO/HEVC", &[encodings, dovi]);
    let t = &parse(&body, 0, &Limits::default()).unwrap()[0];
    assert_eq!(
        t.compression,
        Some(Compression {
            algorithm: 3,
            settings: vec![0, 0, 1],
            scope: 1
        })
    );
    assert!(t.encrypted);
    assert_eq!(
        t.block_additions,
        vec![BlockAddition {
            value: None,
            name: None,
            id_type: 0x6476_6343,
            extra_data: vec![1, 0, 0x10]
        }]
    );
}

#[test]
fn refuses_tracks_missing_what_they_need_or_sharing_a_number() {
    let no_codec = master(
        ids::TRACK_ENTRY,
        &[u(ids::TRACK_NUMBER, 1), u(ids::TRACK_TYPE, 1)],
    );
    assert!(parse(&no_codec, 0, &Limits::default()).is_err());
    let twins = [
        entry_with(1, 2, "A_AAC", &[]),
        entry_with(1, 2, "A_AC3", &[]),
    ]
    .concat();
    assert!(parse(&twins, 0, &Limits::default()).is_err());
}

#[test]
fn keeps_to_the_limit_on_tracks() {
    let three = [
        entry_with(1, 2, "A_AAC", &[]),
        entry_with(2, 2, "A_AAC", &[]),
        entry_with(3, 2, "A_AAC", &[]),
    ]
    .concat();
    let two = Limits {
        max_elements: 2,
        ..Limits::default()
    };
    assert!(matches!(
        parse(&three, 0, &two),
        Err(Error::TooLarge { .. })
    ));
    let other = parse(&entry_with(1, 99, "X", &[]), 0, &Limits::default()).unwrap();
    assert_eq!(other[0].kind, TrackKind::Other(99));
}

#[test]
fn reads_the_highest_block_addition_id_and_a_mappings_name() {
    let mapping = |name: &[u8]| {
        master(
            ids::BLOCK_ADDITION_MAPPING,
            &[
                u(ids::BLOCK_ADD_ID_VALUE, 4),
                el(ids::BLOCK_ADD_ID_NAME, name),
                u(ids::BLOCK_ADD_ID_TYPE, 4),
            ],
        )
    };
    let body = entry_with(
        1,
        1,
        "V_VP9",
        &[u(ids::MAX_BLOCK_ADDITION_ID, 4), mapping(b"ITU-T T.35")],
    );
    let t = &parse(&body, 0, &Limits::default()).unwrap()[0];
    assert_eq!(t.max_block_addition_id, 4);
    assert_eq!(
        t.block_additions,
        vec![BlockAddition {
            value: Some(4),
            name: Some("ITU-T T.35".to_owned()),
            id_type: 4,
            extra_data: Vec::new(),
        }]
    );
    // A name that isn't ASCII is dropped; the mapping and the track still read.
    let body = entry_with(1, 1, "V_VP9", &[mapping(b"caf\xE9")]);
    let t = &parse(&body, 0, &Limits::default()).unwrap()[0];
    assert_eq!(t.max_block_addition_id, 0);
    assert_eq!(t.block_additions[0].name, None);
    assert_eq!(t.block_additions[0].value, Some(4));
    // A malformed highest ID is dropped; the track still reads.
    let body = entry_with(1, 1, "V_VP9", &[el(ids::MAX_BLOCK_ADDITION_ID, &[0; 9])]);
    assert_eq!(
        parse(&body, 0, &Limits::default()).unwrap()[0].max_block_addition_id,
        0
    );
}

#[test]
fn keeps_to_the_limit_on_block_addition_mappings() {
    let mapping = master(ids::BLOCK_ADDITION_MAPPING, &[u(ids::BLOCK_ADD_ID_TYPE, 4)]);
    let three = entry_with(
        1,
        1,
        "V_VP9",
        &[mapping.clone(), mapping.clone(), mapping.clone()],
    );
    let two = Limits {
        max_elements: 2,
        ..Limits::default()
    };
    assert!(matches!(
        parse(&three, 0, &two),
        Err(Error::TooLarge { .. })
    ));
    let fits = entry_with(1, 1, "V_VP9", &[mapping.clone(), mapping]);
    assert_eq!(parse(&fits, 0, &two).unwrap()[0].block_additions.len(), 2);
}

#[test]
fn block_addition_mappings_are_counted_across_the_file_with_their_bytes() {
    let mapping = master(ids::BLOCK_ADDITION_MAPPING, &[u(ids::BLOCK_ADD_ID_TYPE, 4)]);
    let two = |number| entry_with(number, 1, "V_VP9", &[mapping.clone(), mapping.clone()]);
    let file = [two(1), two(2)].concat();
    // Two tracks of two mappings: four in the file, though no track has more than two.
    let limit = |max_elements, max_allocation| Limits {
        max_elements,
        max_allocation,
        ..Limits::default()
    };
    let roomy = Limits::default().max_allocation;
    assert_eq!(parse(&file, 0, &limit(4, roomy)).unwrap().len(), 2);
    assert!(matches!(
        parse(&file, 0, &limit(3, roomy)),
        Err(Error::TooLarge { .. })
    ));
    // Each counts its element's data (all but its two-byte ID and eight-byte size) and the room
    // a mapping takes.
    let each = (mapping.len() - 10 + std::mem::size_of::<BlockAddition>()) as u64;
    assert!(parse(&file, 0, &limit(4, 4 * each)).is_ok());
    assert!(matches!(
        parse(&file, 0, &limit(4, 4 * each - 1)),
        Err(Error::TooLarge { .. })
    ));
}
