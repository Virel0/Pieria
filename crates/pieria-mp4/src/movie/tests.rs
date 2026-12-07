use super::*;
use crate::testing::{atom, be, full};
use crate::track::tests::{hdlr, mdhd, tkhd};

pub(crate) fn mvhd(timescale: u32, duration: u32) -> Vec<u8> {
    full(
        b"mvhd",
        0,
        0,
        &be(&[
            &[0; 8],
            &timescale.to_be_bytes(),
            &duration.to_be_bytes(),
            &[0; 80],
        ]),
    )
}

pub(crate) fn trak(id: u32) -> Vec<u8> {
    atom(
        b"trak",
        &[
            tkhd(id, 3, 1000, 0, 0),
            atom(
                b"mdia",
                &[mdhd(44_100, 44_100, 0x15C7), hdlr(b"soun", b"\0")].concat(),
            ),
        ]
        .concat(),
    )
}

pub(crate) fn ftyp() -> Vec<u8> {
    atom(
        b"ftyp",
        &be(&[b"isom", &512u32.to_be_bytes(), b"isom", b"mp41"]),
    )
}

#[test]
fn finds_the_movie_after_the_media_data_and_reads_its_tracks() {
    let file = [
        ftyp(),
        atom(b"mdat", &[0; 64]),
        atom(b"moov", &[mvhd(1000, 2000), trak(1), trak(2)].concat()),
    ]
    .concat();
    let movie = read(file.as_slice(), &Limits::default()).unwrap();
    assert_eq!(movie.major_brand, Some(FourCc(*b"isom")));
    assert_eq!(
        movie.compatible_brands,
        [FourCc(*b"isom"), FourCc(*b"mp41")]
    );
    assert_eq!(
        (movie.timescale, movie.duration, movie.fragmented),
        (1000, 2000, false)
    );
    assert_eq!(movie.tracks.len(), 2);
    assert_eq!(movie.tracks[1].id, 2);
}

#[test]
fn knows_a_fragmented_file() {
    let file = [
        ftyp(),
        atom(
            b"moov",
            &[mvhd(1000, 0), trak(1), atom(b"mvex", &[])].concat(),
        ),
        atom(b"moof", &[0; 8]),
    ]
    .concat();
    assert!(
        read(file.as_slice(), &Limits::default())
            .unwrap()
            .fragmented
    );
}

#[test]
fn says_what_is_missing_or_unsupported() {
    let no_moov = [ftyp(), atom(b"mdat", &[0; 8])].concat();
    assert!(matches!(
        read(no_moov.as_slice(), &Limits::default()),
        Err(Error::Invalid { .. })
    ));
    let no_header = [ftyp(), atom(b"moov", &trak(1))].concat();
    assert!(matches!(
        read(no_header.as_slice(), &Limits::default()),
        Err(Error::Invalid { .. })
    ));
    let v2 = [ftyp(), atom(b"moov", &full(b"mvhd", 2, 0, &[0; 108]))].concat();
    assert!(matches!(
        read(v2.as_slice(), &Limits::default()),
        Err(Error::Unsupported { .. })
    ));
    let cut = [ftyp(), atom(b"moov", &[mvhd(1000, 0), trak(1)].concat())].concat();
    assert!(matches!(
        read(&cut[..cut.len() - 10], &Limits::default()),
        Err(Error::Truncated { .. })
    ));
    let tracks = Limits {
        max_elements: 1,
        ..Limits::default()
    };
    let two = [
        ftyp(),
        atom(b"moov", &[mvhd(1000, 0), trak(1), trak(2)].concat()),
    ]
    .concat();
    assert!(matches!(
        read(two.as_slice(), &tracks),
        Err(Error::TooLarge { .. })
    ));
}

#[test]
fn ties_apples_note_to_the_track_before_it() {
    let text = b" 00000000 00000840 00000040 000000000000BB80";
    let item = [
        atom(b"mean", b"\0\0\0\0com.apple.iTunes"),
        atom(b"name", b"\0\0\0\0iTunSMPB"),
        atom(b"data", &[&[0, 0, 0, 1, 0, 0, 0, 0][..], text].concat()),
    ]
    .concat();
    let ilst = atom(b"ilst", &atom(b"----", &item));
    let udta = atom(b"udta", &atom(b"meta", &[&[0; 4][..], &ilst].concat()));
    let movie = |parts: &[Vec<u8>]| {
        let file = [ftyp(), atom(b"moov", &parts.concat())].concat();
        read(file.as_slice(), &Limits::default()).unwrap().gapless
    };
    let note = |track| {
        Some(Gapless {
            priming: 2112,
            padding: 64,
            track,
        })
    };
    // ffmpeg trims the track listed last before the note, and none when it comes first.
    let between = [mvhd(1000, 0), trak(1), udta.clone(), trak(2)];
    assert_eq!(movie(&between), note(Some(1)));
    let after = [mvhd(1000, 0), trak(1), trak(2), udta.clone()];
    assert_eq!(movie(&after), note(Some(2)));
    let before = [mvhd(1000, 0), udta, trak(1)];
    assert_eq!(movie(&before), note(None));
}

/// A version 1 movie header gives its duration in 64 bits.
#[test]
fn reads_a_version_1_movie_header() {
    let long = u64::from(u32::MAX) + 9;
    let body = [
        &[0; 16][..],
        &90_000u32.to_be_bytes(),
        &long.to_be_bytes(),
        &[0; 80],
    ]
    .concat();
    let file = [
        ftyp(),
        atom(b"moov", &[full(b"mvhd", 1, 0, &body), trak(1)].concat()),
    ]
    .concat();
    let movie = read(file.as_slice(), &Limits::default()).unwrap();
    assert_eq!((movie.timescale, movie.duration), (90_000, long));
}
