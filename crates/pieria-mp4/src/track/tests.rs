use super::*;
use crate::testing::{atom, be, full};

/// A version 0 track header for track `id`, `flags`, `duration`, `width` × `height`.
pub(crate) fn tkhd(id: u32, flags: u32, duration: u32, width: u32, height: u32) -> Vec<u8> {
    let body = be(&[
        &[0; 8],
        &id.to_be_bytes(),
        &[0; 4],
        &duration.to_be_bytes(),
        &[0; 8 + 2 + 2 + 2 + 2 + 36],
        &(width << 16).to_be_bytes(),
        &(height << 16).to_be_bytes(),
    ]);
    full(b"tkhd", 0, flags, &body)
}

/// A version 0 media header.
pub(crate) fn mdhd(timescale: u32, duration: u32, language: u16) -> Vec<u8> {
    full(
        b"mdhd",
        0,
        0,
        &be(&[
            &[0; 8],
            &timescale.to_be_bytes(),
            &duration.to_be_bytes(),
            &language.to_be_bytes(),
            &[0; 2],
        ]),
    )
}

pub(crate) fn hdlr(subtype: &[u8; 4], name: &[u8]) -> Vec<u8> {
    full(b"hdlr", 0, 0, &be(&[b"mhlr", subtype, &[0; 12], name]))
}

#[test]
fn reads_a_tracks_header_edits_language_and_handler() {
    let edts = atom(
        b"edts",
        &full(
            b"elst",
            0,
            0,
            &be(&[
                &2u32.to_be_bytes(),
                &500u32.to_be_bytes(),
                &(-1i32).to_be_bytes(),
                &0x10000u32.to_be_bytes(),
                &9000u32.to_be_bytes(),
                &1024u32.to_be_bytes(),
                &0x10000u32.to_be_bytes(),
            ]),
        ),
    );
    let mdia = atom(
        b"mdia",
        &[
            mdhd(48_000, 480_000, 0x2A0E),
            hdlr(b"soun", b"SoundHandler\0"),
            full(b"elng", 0, 0, b"ja-JP\0"),
        ]
        .concat(),
    );
    let body = [tkhd(2, 0x3, 10_000, 0, 0), edts, mdia].concat();
    let t = parse(&body, 0, &Limits::default()).unwrap();
    assert_eq!(
        (t.id, t.enabled, t.in_movie, t.duration),
        (2, true, true, 10_000)
    );
    assert_eq!(
        t.edits,
        vec![
            Edit {
                duration: 500,
                media_time: None,
                rate: 0x10000
            },
            Edit {
                duration: 9000,
                media_time: Some(1024),
                rate: 0x10000
            },
        ]
    );
    assert_eq!((t.timescale, t.media_duration), (48_000, 480_000));
    // Apple's worked example: 'jpn' packs to 0x2A0E.
    assert_eq!(t.language, Language::Iso639("jpn".to_owned()));
    assert_eq!(t.language_tag.as_deref(), Some("ja-JP"));
    assert_eq!(
        (t.handler, t.handler_name.as_deref()),
        (FourCc(*b"soun"), Some("SoundHandler"))
    );
}

#[test]
fn reads_macintosh_and_unspecified_languages_and_a_counted_handler_name() {
    assert_eq!(language(0), Language::Macintosh(0));
    assert_eq!(language(11), Language::Macintosh(11));
    assert_eq!(language(0x7FFF), Language::Unspecified);
    assert_eq!(language(0x55C4), Language::Iso639("und".to_owned()));
    let mdia = atom(
        b"mdia",
        &[mdhd(600, 0, 0), hdlr(b"vide", b"\x0cVideo Media ")].concat(),
    );
    let t = parse(
        &[tkhd(1, 1, 0, 1920, 1080), mdia].concat(),
        0,
        &Limits::default(),
    )
    .unwrap();
    assert_eq!((t.width, t.height), (1920, 1080));
    assert_eq!(t.handler_name.as_deref(), Some("Video Media "));
}

#[test]
fn refuses_version_1_headers_and_tracks_missing_their_headers() {
    let v1 = full(b"tkhd", 1, 0, &[0; 92]);
    assert!(matches!(
        parse(&v1, 0, &Limits::default()),
        Err(Error::Unsupported { .. })
    ));
    let no_media = tkhd(1, 1, 0, 0, 0);
    assert!(matches!(
        parse(&no_media, 0, &Limits::default()),
        Err(Error::Invalid { .. })
    ));
    let zero_scale = [tkhd(1, 1, 0, 0, 0), atom(b"mdia", &mdhd(0, 0, 0))].concat();
    assert!(parse(&zero_scale, 0, &Limits::default()).is_err());
    let bad_tag = atom(
        b"mdia",
        &[mdhd(1, 0, 0), full(b"elng", 0, 0, b"en GB\0")].concat(),
    );
    assert!(
        parse(
            &[tkhd(1, 1, 0, 0, 0), bad_tag].concat(),
            0,
            &Limits::default()
        )
        .is_err()
    );
}

#[test]
fn keeps_to_the_limit_on_edits() {
    let edts = atom(
        b"edts",
        &full(b"elst", 0, 0, &be(&[&u32::MAX.to_be_bytes()])),
    );
    let body = [tkhd(1, 1, 0, 0, 0), edts, atom(b"mdia", &mdhd(1, 0, 0))].concat();
    assert!(matches!(
        parse(&body, 0, &Limits::default()),
        Err(Error::TooLarge { .. })
    ));
}

#[test]
fn reads_track_references_by_type() {
    let tref = atom(
        b"tref",
        &[
            atom(b"chap", &be(&[&3u32.to_be_bytes(), &5u32.to_be_bytes()])),
            atom(b"tmcd", &0u32.to_be_bytes()),
        ]
        .concat(),
    );
    let body = [tkhd(1, 1, 0, 0, 0), tref, atom(b"mdia", &mdhd(1, 0, 0))].concat();
    let t = parse(&body, 0, &Limits::default()).unwrap();
    assert_eq!(
        t.references,
        vec![
            Reference {
                kind: FourCc(*b"chap"),
                tracks: vec![3, 5]
            },
            Reference {
                kind: FourCc(*b"tmcd"),
                tracks: vec![0]
            },
        ]
    );
    // Without a tref, none.
    let body = [tkhd(1, 1, 0, 0, 0), atom(b"mdia", &mdhd(1, 0, 0))].concat();
    assert!(
        parse(&body, 0, &Limits::default())
            .unwrap()
            .references
            .is_empty()
    );
}

#[test]
fn keeps_to_the_limit_on_references() {
    let limits = Limits {
        max_elements: 1,
        ..Limits::default()
    };
    let tref = atom(b"tref", &atom(b"chap", &[0; 8]));
    let body = [tkhd(1, 1, 0, 0, 0), tref, atom(b"mdia", &mdhd(1, 0, 0))].concat();
    assert!(matches!(
        parse(&body, 0, &limits),
        Err(Error::TooLarge { .. })
    ));
}
