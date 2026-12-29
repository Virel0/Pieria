#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use super::*;
use crate::testing::{chunk, file, list, pcm, video};

#[test]
fn reads_the_header_list_and_notes_each_riff_parts_data() {
    let mut data = file(
        &[video(b"XVID", 2, &[]), pcm(4)],
        &[chunk(b"00dc", b"ab"), chunk(b"01wb", b"cdef")],
        &[],
    );
    data.extend(list(
        b"RIFF",
        b"AVIX",
        &[list(b"LIST", b"movi", &[chunk(b"00dc", b"gh")])],
    ));
    let avi = read(data.as_slice(), &Limits::default()).unwrap();
    assert_eq!(avi.main.width, 64);
    assert_eq!(avi.streams.len(), 2);
    assert_eq!(avi.movi.len(), 2);
    assert_eq!(avi.idx1, None);
    let second = avi.movi[1];
    assert_eq!(&data[second.data_at as usize..][..4], b"00dc");
}

#[test]
fn refuses_files_that_arent_avi_and_avi_without_headers() {
    let wav = list(b"RIFF", b"WAVE", &[]);
    assert!(matches!(
        read(wav.as_slice(), &Limits::default()),
        Err(Error::Unsupported { .. })
    ));
    let bare = list(b"RIFF", b"AVI ", &[list(b"LIST", b"movi", &[])]);
    assert!(matches!(
        read(bare.as_slice(), &Limits::default()),
        Err(Error::Invalid { .. })
    ));
}

#[test]
fn a_file_cut_inside_its_data_still_reads() {
    let data = file(&[video(b"XVID", 2, &[])], &[chunk(b"00dc", &[7; 100])], &[]);
    let cut = &data[..data.len() - 60];
    let avi = read(cut, &Limits::default()).unwrap();
    assert_eq!(avi.movi[0].end, cut.len() as u64);
    assert!(avi.cut_short);
    assert!(!read(data.as_slice(), &Limits::default()).unwrap().cut_short);
}

#[test]
fn a_header_list_past_the_allocation_limit_is_refused() {
    let data = file(&[video(b"XVID", 2, &[])], &[], &[]);
    let limits = Limits {
        max_allocation: 64,
        ..Limits::default()
    };
    assert!(matches!(
        read(data.as_slice(), &limits),
        Err(Error::TooLarge { .. })
    ));
}

#[test]
fn reads_what_the_file_says_of_itself() {
    let texts = [
        chunk(b"INAM", b"A title\0junk\0"),
        chunk(b"iart", "  Zo\u{eb}".as_bytes()),
        chunk(b"ICMT", b"caf\xe9\0"),
        chunk(b"IGNR", b""),
    ];
    let info = |items: &[Vec<u8>]| {
        let data = file(
            &[video(b"XVID", 2, &[])],
            &[],
            &[list(b"LIST", b"INFO", items)],
        );
        read(data.as_slice(), &Limits::default()).unwrap().info
    };
    let expected = [
        (*b"INAM", "A title"),
        (*b"IART", "Zo\u{eb}"),
        (*b"ICMT", "caf\u{e9}"),
        (*b"IGNR", ""),
    ];
    let expected = expected.map(|(code, text)| (code, text.to_owned()));
    assert_eq!(info(&texts), expected);
    // One cut short ends the list; what came before it stays.
    let mut cut = texts[..1].to_vec();
    cut.push(b"IART\xff\0\0\0abc".to_vec());
    assert_eq!(info(&cut), expected[..1]);
}
