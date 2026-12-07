use super::*;
use crate::report::Colour;
use pieria_mp4::{Movie, Track};
use timing::Timing;

#[test]
fn reads_colr_nclc_and_nclx_codes() {
    let nclc = [b"nclc".as_slice(), &[0, 9, 0, 16, 0, 9]].concat();
    assert_eq!(
        colr(&nclc),
        Some(Colour {
            primaries: 9,
            transfer: 16,
            matrix: 9,
            full_range: None
        })
    );
    // nclx's range byte isn't read.
    let nclx = [b"nclx".as_slice(), &[0, 1, 0, 1, 0, 1, 0x80]].concat();
    assert_eq!(
        colr(&nclx).map(|c| (c.transfer, c.full_range)),
        Some((1, None))
    );
    // A code too large for H.273 reads as unspecified.
    let big = [b"nclc".as_slice(), &[1, 0, 0, 1, 0, 1]].concat();
    assert_eq!(colr(&big).map(|c| c.primaries), Some(2));
    // Other forms, such as an ICC profile, and short atoms give nothing.
    assert_eq!(colr(b"prof\0\0\0\0\0\0"), None);
    assert_eq!(colr(b"nclc\0\x01"), None);
}

#[test]
fn reads_pasp_and_fiel() {
    assert_eq!(pasp(&[0, 0, 0, 40, 0, 0, 0, 33]), Some((40, 33)));
    assert_eq!(pasp(&[0, 0, 0, 4, 0, 0, 0, 2]), Some((2, 1)));
    assert_eq!(pasp(&[0, 0, 0, 0, 0, 0, 0, 1]), None);
    assert_eq!(pasp(&[0, 0, 0, 1]), None);
    assert_eq!(fiel(&[1, 0]), Some(false));
    assert_eq!(fiel(&[2, 9]), Some(true));
    assert_eq!(fiel(&[3, 0]), None);
    assert_eq!(fiel(&[]), None);
}

#[test]
fn names_codecs_by_format_and_object_type() {
    assert_eq!(Codec::from_mp4(*b"hev1", None), Codec::Hevc);
    assert_eq!(Codec::from_mp4(*b"dvh1", None), Codec::Hevc);
    assert_eq!(Codec::from_mp4(*b"dav1", None), Codec::Av1);
    assert_eq!(Codec::from_mp4(*b"mp4a", Some(0x40)), Codec::Aac);
    assert_eq!(Codec::from_mp4(*b"mp4a", Some(0x67)), Codec::Aac);
    assert_eq!(Codec::from_mp4(*b"mp4a", Some(0xA9)), Codec::Dts);
    assert_eq!(Codec::from_mp4(*b"dtsl", None), Codec::Dts);
    assert_eq!(Codec::from_mp4(*b"dtsx", None), Codec::DtsUhd);
    assert_eq!(Codec::from_mp4(*b"mlpa", None), Codec::TrueHd);
    assert_eq!(Codec::from_mp4(*b"sowt", None), Codec::Pcm);
    assert_eq!(Codec::from_mp4(*b"tx3g", None), Codec::MovText);
    // MPEG-1 and MPEG-2 audio objects can be any layer, which the object type doesn't say;
    // ffprobe names both MP3.
    assert_eq!(Codec::from_mp4(*b"mp4a", Some(0x6B)), Codec::Mp3);
    assert_eq!(Codec::from_mp4(*b"mp4a", Some(0x69)), Codec::Mp3);
    assert_eq!(
        Codec::from_mp4(*b"mp4a", Some(0x6C)),
        Codec::Other("mp4a.6C".into())
    );
    assert_eq!(Codec::from_mp4(*b"mp4a", None), Codec::Other("mp4a".into()));
    assert_eq!(Codec::from_mp4(*b"ac-4", None), Codec::Other("ac-4".into()));
}

#[test]
fn tells_mp4_files_by_their_first_atom() {
    let limits = Limits::default();
    for kind in [b"moov", b"mdat", b"free", b"wide", b"skip", b"pnot"] {
        let head = [[0, 0, 0, 8].as_slice(), kind].concat();
        // Recognised, then refused for having no movie.
        assert!(
            !matches!(
                crate::probe(&head[..], &limits),
                Err(Error::Unsupported { what, .. }) if what.contains("doesn't describe")
            ),
            "{kind:?}"
        );
    }
    assert!(matches!(
        crate::probe(&b"\0\0\0\x08abcd"[..], &limits),
        Err(Error::Unsupported { what, .. }) if what.contains("doesn't describe")
    ));
}

fn track(edits: Vec<pieria_mp4::Edit>) -> Track {
    Track {
        id: 1,
        enabled: true,
        in_movie: true,
        duration: 0,
        width: 0,
        height: 0,
        edits,
        references: Vec::new(),
        timescale: 48_000,
        media_duration: 0,
        language: pieria_mp4::Language::Unspecified,
        language_tag: None,
        handler: pieria_mp4::FourCc(*b"soun"),
        handler_name: None,
        entries: Vec::new(),
        sample_tables: pieria_mp4::SampleTables::default(),
    }
}

#[test]
fn starts_a_track_where_its_edit_list_says() {
    let movie = Movie {
        major_brand: None,
        compatible_brands: Vec::new(),
        timescale: 1000,
        duration: 0,
        fragmented: false,
        tracks: Vec::new(),
        fragment_defaults: Vec::new(),
        gapless: None,
    };
    let edit = |duration, media_time| pieria_mp4::Edit {
        duration,
        media_time,
        rate: 0x10000,
    };
    let timing = |earliest| Timing {
        earliest: Some(earliest),
        ..Timing::default()
    };
    // No edit list: at its earliest sample's time, 4800 ticks of 48 kHz.
    assert_eq!(
        track_start(&movie, &track(vec![]), &timing(4800)),
        Some(100_000_000)
    );
    // An empty edit of 10 s, then the media from its start.
    let t = track(vec![edit(10_000, None), edit(1000, Some(0))]);
    assert_eq!(track_start(&movie, &t, &timing(0)), Some(10_000_000_000));
    // Encoder delay skipped by the edit: the samples before 1024 aren't shown.
    let t = track(vec![edit(1000, Some(1024))]);
    assert_eq!(track_start(&movie, &t, &timing(0)), Some(0));
    // A first frame shown 4800 ticks after the edit's media time starts the track that late.
    let t = track(vec![edit(1000, Some(0))]);
    assert_eq!(track_start(&movie, &t, &timing(4800)), Some(100_000_000));
    // No samples, no start.
    assert_eq!(track_start(&movie, &t, &Timing::default()), None);
}
