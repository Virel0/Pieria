use pieria_core::{Error, Limits};

use crate::testing::{atom, full};
use crate::{Movie, read};

/// The start of a file whose movie has no tracks, then an `mdat` said to be of `size` bytes.
fn file(size: u32) -> Vec<u8> {
    let mut header = [0; 96];
    header[10] = 1; // 256 ticks a second.
    let movie = atom(b"moov", &full(b"mvhd", 0, 0, &header));
    let mut mdat = size.to_be_bytes().to_vec();
    mdat.extend_from_slice(b"mdat");
    mdat.resize(100, 7);
    [atom(b"ftyp", b"isom\0\0\0\0"), movie, mdat].concat()
}

fn cut(movie: &Movie, file: &[u8], ended: Error) -> Option<u64> {
    movie.cut_short(file, &Err(ended), &Limits::default())
}

#[test]
fn a_last_atom_past_the_files_end_is_a_cut() {
    let file = file(5000);
    let size = file.len() as u64;
    let movie = read(&file[..], &Limits::default()).unwrap();
    assert_eq!(
        cut(&movie, &file, Error::Truncated { at: size }),
        Some(size)
    );
    let sooner = Error::Truncated { at: size - 1 };
    assert_eq!(cut(&movie, &file, sooner), None, "not at the file's end");
    let invalid = Error::Invalid {
        at: size,
        what: "x",
    };
    assert_eq!(cut(&movie, &file, invalid), None);
    let ended = movie.cut_short(&file[..], &Ok(()), &Limits::default());
    assert_eq!(ended, None, "read to the end of what the movie lists");
    assert_eq!(movie.ends_early(&file[..], &Limits::default()), Some(size));
}

#[test]
fn a_whole_file_isnt_cut_whatever_its_tables_say() {
    let file = file(100);
    let size = file.len() as u64;
    let movie = read(&file[..], &Limits::default()).unwrap();
    assert_eq!(cut(&movie, &file, Error::Truncated { at: size }), None);
}

#[test]
fn a_cut_inside_an_atoms_header_is_a_cut() {
    let mut file = file(100);
    file.extend_from_slice(&[0, 0, 1]);
    let size = file.len() as u64;
    let movie = read(&file[..], &Limits::default()).unwrap();
    assert_eq!(
        cut(&movie, &file, Error::Truncated { at: size }),
        Some(size)
    );
    // With every sample there, they may as well be bytes left behind the last atom.
    assert_eq!(movie.ends_early(&file[..], &Limits::default()), None);
}

/// A movie in fragments, then atoms of these kinds, 100 bytes each, the last as it's given.
fn fragmented(kinds: &[&[u8; 4]], last: usize) -> (Movie, Vec<u8>) {
    let mut file = [
        atom(b"ftyp", b"isom\0\0\0\0"),
        atom(
            b"moov",
            &[full(b"mvhd", 0, 0, &[1; 96]), atom(b"mvex", &[])].concat(),
        ),
    ]
    .concat();
    for kind in kinds {
        file.extend_from_slice(&atom(kind, &[0; 92]));
    }
    file.truncate(file.len() - 100 + last);
    (read(&file[..], &Limits::default()).unwrap(), file)
}

#[test]
fn a_fragmented_files_cut_shows_with_every_sample_read() {
    let limits = Limits::default();
    let ended = |kinds: &[&[u8; 4]], last| {
        let (movie, file) = fragmented(kinds, last);
        let cut = movie.cut_short(&file[..], &Ok(()), &limits);
        assert!(cut.is_none_or(|at| at == file.len() as u64));
        cut.is_some()
    };
    assert!(ended(&[b"moof", b"mdat"], 60), "inside the data");
    assert!(ended(&[b"moof", b"mdat", b"moof"], 60), "inside a fragment");
    assert!(ended(&[b"moof", b"mdat", b"moof"], 100), "before its data");
    assert!(!ended(&[b"moof", b"mdat"], 100), "whole");
    assert!(!ended(&[b"moof", b"mdat", b"free"], 4), "bytes left behind");
    assert!(!ended(&[b"mdat", b"moof"], 100), "its data came first");
    assert!(!ended(&[b"mdat", b"moof", b"mdat", b"moof"], 100));
}
