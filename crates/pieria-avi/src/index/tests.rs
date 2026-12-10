#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use super::*;
use crate::read;
use crate::testing::{chunk, file, find, idx1, list, pcm, video};

fn index_of(data: &[u8]) -> Index {
    let avi = read(data, &Limits::default()).unwrap();
    read_index(data, &avi, &Limits::default()).unwrap()
}

/// Two video frames and a PCM chunk, indexed by idx1 counting from `movi`, or from the file's
/// start with `absolute`.
fn indexed(absolute: bool) -> Vec<u8> {
    let data = [
        chunk(b"00dc", b"key!"),
        chunk(b"01wb", b"pcm"),
        chunk(b"00dc", b"p"),
    ];
    let bare = file(&[video(b"XVID", 2, &[]), pcm(2)], &data, &[]);
    let movi = find(&bare, b"movi") as u32;
    let base = if absolute { movi } else { 0 };
    let index = idx1(&[
        (b"00dc", 0x10, base + 4, 4),
        (b"01wb", 0x10, base + 16, 3),
        (b"00dc", 0, base + 28, 1),
    ]);
    file(&[video(b"XVID", 2, &[]), pcm(2)], &data, &[index])
}

#[test]
fn reads_idx1_counting_from_the_movi_list_or_the_files_start() {
    for absolute in [false, true] {
        let data = indexed(absolute);
        let index = index_of(&data);
        assert_eq!(index.kind, IndexKind::Idx1);
        let video = &index.streams[0];
        assert_eq!(video.len(), 2);
        assert_eq!(
            (video[0].keyframe, video[1].keyframe),
            (Some(true), Some(false))
        );
        assert_eq!(&data[video[0].offset as usize..][..4], b"key!");
        assert_eq!(&data[index.streams[1][0].offset as usize..][..3], b"pcm");
    }
}

#[test]
fn an_idx1_pointing_at_no_chunk_gives_way_to_a_walk_of_the_data() {
    let mut data = indexed(false);
    let at = find(&data, b"idx1") + 8 + 8;
    data[at] = data[at].wrapping_add(40);
    let index = index_of(&data);
    assert_eq!(index.kind, IndexKind::Scanned);
    assert_eq!(index.streams[0].len(), 2);
    assert!(index.streams[0].iter().all(|e| e.keyframe.is_none()));
}

#[test]
fn walks_rec_lists_and_skips_palette_changes_and_unknown_streams() {
    let data = file(
        &[video(b"MJPG", 2, &[])],
        &[
            list(
                b"LIST",
                b"rec ",
                &[chunk(b"00dc", b"a"), chunk(b"00pc", b"pal")],
            ),
            chunk(b"07dc", b"other"),
            chunk(b"JUNK", b"...."),
            chunk(b"00dc", b"b"),
        ],
        &[],
    );
    let index = index_of(&data);
    assert_eq!(index.kind, IndexKind::Scanned);
    let sizes: Vec<u32> = index.streams[0].iter().map(|e| e.size).collect();
    assert_eq!(sizes, [1, 1]);
}

#[test]
fn a_file_cut_short_keeps_the_chunks_it_holds_whole() {
    let data = file(
        &[video(b"MJPG", 3, &[])],
        &[
            chunk(b"00dc", &[1; 10]),
            chunk(b"00dc", &[2; 10]),
            chunk(b"00dc", &[3; 10]),
        ],
        &[],
    );
    let cut = &data[..data.len() - 5];
    let index = index_of(cut);
    assert_eq!(index.streams[0].len(), 2);
    // An index listing a chunk past the end loses it too.
    let indexed = indexed(false);
    let movi = find(&indexed, b"movi");
    let cut = &indexed[..movi + 30];
    assert_eq!(index_of(cut).streams[0].len(), 1);
}

#[test]
fn prefers_opendmls_indexes_and_walks_parts_idx1_doesnt_cover() {
    // A standard index in the header pointing at the second frame only.
    let mut indx = 2u16.to_le_bytes().to_vec();
    indx.extend_from_slice(&[0, 1]);
    indx.extend_from_slice(&1u32.to_le_bytes());
    indx.extend_from_slice(b"00dc");
    let frames = [chunk(b"00dc", b"one"), chunk(b"00dc", b"two")];
    let probe = file(&[video(b"MJPG", 2, &[])], &frames, &[]);
    let second = find(&probe, b"two") as u64;
    let build = |indx: &[u8]| {
        let header = video(b"MJPG", 2, &[chunk(b"indx", indx)]);
        let shift = header.len() - video(b"MJPG", 2, &[]).len();
        (header, shift as u64)
    };
    let (_, shift) = build(&[indx.clone(), vec![0; 20]].concat());
    indx.extend_from_slice(&(second + shift).to_le_bytes());
    indx.extend_from_slice(&[0; 4]);
    indx.extend_from_slice(&[0, 0, 0, 0, 3, 0, 0, 0]);
    let (header, _) = build(&indx);
    let data = file(&[header], &frames, &[]);
    let index = index_of(&data);
    assert_eq!(index.kind, IndexKind::OpenDml);
    assert_eq!(index.streams[0].len(), 1);
    assert_eq!(&data[index.streams[0][0].offset as usize..][..3], b"two");

    let mut parts = indexed(false);
    parts.extend(list(
        b"RIFF",
        b"AVIX",
        &[list(b"LIST", b"movi", &[chunk(b"00dc", b"x")])],
    ));
    let index = index_of(&parts);
    assert_eq!(index.kind, IndexKind::Idx1);
    assert_eq!(index.streams[0].len(), 3);
    assert_eq!(index.streams[0][2].keyframe, None);
}

#[test]
fn holds_entries_within_the_limits() {
    let data = indexed(false);
    let avi = read(data.as_slice(), &Limits::default()).unwrap();
    let limits = Limits {
        max_elements: 2,
        ..Limits::default()
    };
    assert!(matches!(
        read_index(data.as_slice(), &avi, &limits),
        Err(Error::TooLarge { .. })
    ));
}
