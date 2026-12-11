#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use super::*;
use crate::testing::{chunk, words};

/// A base index header: words per entry, type, entries in use, then the next two words (a
/// standard index's base offset, or a super index's first reserved words) and one more.
fn base_header(longs: u16, kind: u8, entries: u32, base: u64) -> Vec<u8> {
    let mut out = longs.to_le_bytes().to_vec();
    out.extend_from_slice(&[0, kind]);
    out.extend_from_slice(&words(&[entries]));
    out.extend_from_slice(b"00dc");
    out.extend_from_slice(&base.to_le_bytes());
    out.extend_from_slice(&words(&[0]));
    out
}

#[test]
fn reads_a_super_index_passing_over_unused_entries() {
    let mut data = base_header(4, INDEX_OF_INDEXES, 3, 0);
    data.extend_from_slice(&1000u64.to_le_bytes());
    data.extend_from_slice(&words(&[64, 25]));
    data.extend_from_slice(&[0; 16]);
    data.extend_from_slice(&5000u64.to_le_bytes());
    data.extend_from_slice(&words(&[32, 10]));
    let indx = parse_indx(&data, 0, &Limits::default()).unwrap();
    assert_eq!(
        indx,
        Indx::Super(vec![
            SuperEntry {
                offset: 1000,
                size: 64
            },
            SuperEntry {
                offset: 5000,
                size: 32
            }
        ])
    );
}

#[test]
fn reads_a_standard_index_with_keyframes_by_the_top_bit() {
    let mut data = base_header(2, INDEX_OF_CHUNKS, 2, 1 << 32);
    data.extend_from_slice(&words(&[8, 100, 116, 20 | NOT_KEYFRAME]));
    let Indx::Chunks(entries) = parse_indx(&data, 0, &Limits::default()).unwrap() else {
        panic!()
    };
    assert_eq!(
        entries,
        vec![
            Entry {
                offset: (1 << 32) + 8,
                size: 100,
                keyframe: Some(true)
            },
            Entry {
                offset: (1 << 32) + 116,
                size: 20,
                keyframe: Some(false)
            }
        ]
    );
}

#[test]
fn reads_a_field_index_by_its_first_two_words() {
    let mut data = base_header(3, INDEX_OF_CHUNKS, 1, 0);
    data.extend_from_slice(&words(&[8, 100, 58]));
    let Indx::Chunks(entries) = parse_indx(&data, 0, &Limits::default()).unwrap() else {
        panic!()
    };
    assert_eq!(entries[0].size, 100);
}

#[test]
fn refuses_other_kinds_counts_past_the_limits_and_short_entries() {
    let data = base_header(2, 0x80, 0, 0);
    assert!(matches!(
        parse_indx(&data, 0, &Limits::default()),
        Err(Error::Unsupported { .. })
    ));
    let data = base_header(2, INDEX_OF_CHUNKS, 9, 0);
    let limits = Limits {
        max_elements: 8,
        ..Limits::default()
    };
    assert!(matches!(
        parse_indx(&data, 0, &limits),
        Err(Error::TooLarge { .. })
    ));
    let data = base_header(1, INDEX_OF_CHUNKS, 1, 0);
    assert!(parse_indx(&data, 0, &Limits::default()).is_err());
    let data = base_header(2, INDEX_OF_CHUNKS, 1, 0);
    assert!(matches!(
        parse_indx(&data, 0, &Limits::default()),
        Err(Error::Truncated { .. })
    ));
}

#[test]
fn reads_a_standard_index_chunk_where_the_super_index_points() {
    let mut body = base_header(2, INDEX_OF_CHUNKS, 2, 4);
    body.extend_from_slice(&words(&[10, 6, 30, 2 | NOT_KEYFRAME]));
    let mut file = vec![0u8; 4];
    file.extend(chunk(b"ix00", &body));
    let source = Buffered::new(file.as_slice());
    let mut out = Vec::new();
    read_standard(&source, 4, &mut out, 0, &Limits::default()).unwrap();
    assert_eq!(out.len(), 2);
    assert_eq!(
        (out[1].offset, out[1].size, out[1].keyframe),
        (34, 2, Some(false))
    );
}

#[test]
fn refuses_a_standard_index_claiming_more_entries_than_it_holds() {
    let mut body = base_header(2, INDEX_OF_CHUNKS, 3, 0);
    body.extend_from_slice(&words(&[10, 6]));
    let file = chunk(b"ix00", &body);
    let source = Buffered::new(file.as_slice());
    let mut out = Vec::new();
    assert!(matches!(
        read_standard(&source, 0, &mut out, 0, &Limits::default()),
        Err(Error::Invalid { .. })
    ));
    let super_file = chunk(b"ix00", &base_header(4, INDEX_OF_INDEXES, 0, 0));
    let source = Buffered::new(super_file.as_slice());
    assert!(read_standard(&source, 0, &mut out, 0, &Limits::default()).is_err());
}
