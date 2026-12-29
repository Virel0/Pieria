#![allow(clippy::unwrap_used, reason = "a test stops at the first surprise")]

use super::*;
use crate::testing::{after, audio, object, stream, times, utf16, video, wave};

fn read(objects: &[Vec<u8>]) -> Result<Header, Error> {
    let mut bytes = vec![0; 6];
    bytes.extend(objects.concat());
    parse(&bytes, 24, &Limits::default())
}

/// An object holding `objects`, as the header's second level does.
fn more(objects: &[Vec<u8>]) -> Vec<u8> {
    object(MORE, &[vec![0; 22], objects.concat()].concat())
}

/// A stream's details, `after` following what's read of them: two counts, and what they count.
fn details(number: u16, bit_rate: u32, language: u16, after: &[u8]) -> Vec<u8> {
    let mut b = vec![0; 16];
    b.extend(bit_rate.to_le_bytes());
    b.extend([0; 28]);
    b.extend([number.to_le_bytes(), language.to_le_bytes()].concat());
    b.extend([0; 8]);
    b.extend(after);
    object(STREAM_DETAILS, &b)
}

fn languages(names: &[&str]) -> Vec<u8> {
    let mut b = (names.len() as u16).to_le_bytes().to_vec();
    for name in names {
        let text = utf16(name);
        b.push(text.len() as u8);
        b.extend(text);
    }
    object(LANGUAGES, &b)
}

fn value(number: u16, name: &str, kind: u16, value: u32) -> Vec<u8> {
    let name = utf16(name);
    let mut b = vec![0; 2];
    for n in [number, name.len() as u16, kind] {
        b.extend(n.to_le_bytes());
    }
    b.extend(4u32.to_le_bytes());
    b.extend(name);
    b.extend(value.to_le_bytes());
    b
}

#[test]
fn streams_take_their_language_and_bit_rate_by_number() {
    let extra = more(&[
        languages(&["en", ""]),
        details(2, 300_000, 0, &[0; 4]),
        details(1, 0, 1, &[0; 4]),
    ]);
    let h = read(&[audio(1), extra, audio(2)]).unwrap();
    let told: Vec<_> = h
        .streams
        .iter()
        .map(|s| (s.number, s.language.as_deref(), s.bit_rate))
        .collect();
    assert_eq!(told, [(1, None, None), (2, Some("en"), Some(300_000))]);
}

#[test]
fn a_streams_pixel_shape_needs_both_sides() {
    let both = [
        2u16.to_le_bytes().to_vec(),
        value(1, "AspectRatioX", 3, 4),
        value(1, "AspectRatioY", 3, 3),
    ];
    let h = read(&[
        video(1, *b"WMV2", &[]),
        more(&[object(STREAM_VALUES, &both.concat())]),
    ]);
    assert_eq!(h.unwrap().streams[0].pixel_aspect, Some((4, 3)));
    let one = [1u16.to_le_bytes().to_vec(), value(1, "AspectRatioX", 3, 4)];
    let h = read(&[
        video(1, *b"WMV2", &[]),
        more(&[object(STREAM_VALUES, &one.concat())]),
    ]);
    assert_eq!(h.unwrap().streams[0].pixel_aspect, None);
}

#[test]
fn what_wasnt_seen_is_refused() {
    let unseen = [0x55; 16];
    for objects in [
        vec![stream(unseen, &wave(1), &after(1, 1, 1), 1)],
        // A stream numbered 0, and numbers with bits above the low 7.
        vec![audio(0)],
        vec![audio(128)],
        vec![audio(0x8001)],
    ] {
        assert!(matches!(read(&objects), Err(Error::Unsupported { .. })));
    }
}

#[test]
fn objects_of_other_kinds_are_passed_over() {
    let other = || object([0x55; 16], b"anything");
    let inner = more(&[other(), details(1, 9, 0, &[0; 4]), other()]);
    let h = read(&[other(), audio(1), inner, other()]).unwrap();
    assert_eq!(h.streams.len(), 1);
    assert_eq!(h.streams[0].bit_rate, Some(9));
}

#[test]
fn a_stream_can_be_described_inside_its_details() {
    // One of the first list, two bytes and a text by its size, and one of the second, 18 bytes and
    // others by theirs.
    let mut after = vec![1, 0, 1, 0, 0, 0, 2, 0, b'a', 0];
    after.extend([0; 18]);
    after.extend([3, 0, 0, 0, 1, 2, 3]);
    after.extend(object([0x55; 16], b"other"));
    after.extend(audio(2));
    let h = read(&[audio(1), more(&[details(2, 9, 0, &after)])]).unwrap();
    let told: Vec<_> = h.streams.iter().map(|s| (s.number, s.bit_rate)).collect();
    assert_eq!(told, [(1, None), (2, Some(9))]);
    after.pop();
    let cut = read(&[more(&[details(2, 9, 0, &after)])]);
    assert!(matches!(cut, Err(Error::Truncated { .. })));
}

#[test]
fn audio_says_how_its_frames_are_stored() {
    let spread = |rows| {
        let after = after(rows, 6, 2);
        let h = read(&[stream(AUDIO, &wave(1), &after, 1)]).unwrap();
        h.streams[0].spread
    };
    let (row, piece) = (6, 2);
    assert_eq!(
        spread(3),
        Some(Spread {
            rows: 3,
            row,
            piece
        })
    );
    assert_eq!((spread(1), spread(0)), (None, None));
}

#[test]
fn two_streams_of_one_number_are_refused() {
    assert!(matches!(
        read(&[audio(1), audio(1)]),
        Err(Error::Invalid { .. })
    ));
}

#[test]
fn an_object_cut_short_or_too_small_is_refused() {
    let mut cut = audio(1);
    cut.pop();
    assert!(matches!(read(&[cut]), Err(Error::Truncated { .. })));
    let mut small = object(TAGS, &[]);
    small[16] = 23;
    assert!(matches!(read(&[small]), Err(Error::Invalid { at: 30, .. })));
}

#[test]
fn tags_come_by_place_and_by_name() {
    let (title, comment) = (utf16("A title"), utf16("A comment"));
    let mut places = Vec::new();
    for size in [title.len(), 0, 0, comment.len(), 0] {
        places.extend((size as u16).to_le_bytes());
    }
    places.extend([title, comment].concat());
    let mut named = 2u16.to_le_bytes().to_vec();
    for (name, kind, text) in [("WM/Genre", 0u16, "Rock"), ("Number", 3, "")] {
        let (name, text) = (utf16(name), utf16(text));
        named.extend((name.len() as u16).to_le_bytes());
        named.extend(name);
        named.extend([kind.to_le_bytes(), (text.len() as u16).to_le_bytes()].concat());
        named.extend(text);
    }
    let h = read(&[object(TITLES, &places), object(TAGS, &named)]).unwrap();
    let tags: Vec<_> = h
        .tags
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    // The value that isn't text is left out.
    let expected = [
        ("title", "A title"),
        ("comment", "A comment"),
        ("WM/Genre", "Rock"),
    ];
    assert_eq!(tags, expected);
}

/// Chapters, `before` between their number and the first.
fn chapters(before: &[u8]) -> Vec<u8> {
    let mut b = vec![0; 16];
    b.extend(1u32.to_le_bytes());
    b.extend(before);
    b.extend([0; 8]);
    b.extend((3600u64 * 10_000).to_le_bytes());
    b.extend([0; 10]);
    b.extend(4u32.to_le_bytes());
    b.extend(utf16("One"));
    object(CHAPTERS, &b)
}

#[test]
fn chapters_count_from_the_files_start() {
    // With nothing before them, as ffmpeg writes, and with a text of 4 bytes.
    for before in [&[0; 4][..], &[9, 0, 4, 0, b'a', 0, b'b', 0]] {
        let h = read(&[chapters(before), times(0, 1000, 2, (100, 100))]).unwrap();
        let one = Chapter {
            start: 5_000_000,
            title: "One".to_owned(),
        };
        assert_eq!(h.chapters, [one]);
    }
}

#[test]
fn a_duration_needs_the_size_the_file_has() {
    // ffprobe gave one for sizes 515 more and 490 less than the file's 10,329, and none for one
    // further either way.
    let duration = |size: u64| {
        let h = read(&[times(size, 1000, 2, (100, 100))]).unwrap();
        h.file.unwrap().duration_ms(Some(10_329))
    };
    for size in [0, 10_329, 10_844, 9839] {
        assert_eq!(duration(size), Some(1000), "{size}");
    }
    for size in [1, 10_845, 9838] {
        assert_eq!(duration(size), None, "{size}");
    }
    let unfinished = read(&[times(0, 1000, 3, (100, 100))]).unwrap();
    assert_eq!(unfinished.file.unwrap().duration_ms(None), None);
}
