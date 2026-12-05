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
    let v1 = [ftyp(), atom(b"moov", &full(b"mvhd", 1, 0, &[0; 108]))].concat();
    assert!(matches!(
        read(v1.as_slice(), &Limits::default()),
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
