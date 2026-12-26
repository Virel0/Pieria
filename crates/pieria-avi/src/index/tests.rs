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

/// A standard index chunk of `count` entries, each pointing at offset 8 of the file with 4
/// bytes, keyframes.
fn standard_chunk(count: u32) -> Vec<u8> {
    let mut body = 2u16.to_le_bytes().to_vec();
    body.extend_from_slice(&[0, 1]);
    body.extend_from_slice(&count.to_le_bytes());
    body.extend_from_slice(b"00dc");
    body.extend_from_slice(&[0; 12]);
    for _ in 0..count {
        body.extend_from_slice(&[8, 0, 0, 0, 4, 0, 0, 0]);
    }
    chunk(b"ix00", &body)
}

/// A super index of `offsets`.
fn super_index(offsets: &[u64]) -> Vec<u8> {
    let mut body = 4u16.to_le_bytes().to_vec();
    body.extend_from_slice(&[0, 0]);
    body.extend_from_slice(&(offsets.len() as u32).to_le_bytes());
    body.extend_from_slice(b"00dc");
    body.extend_from_slice(&[0; 12]);
    for o in offsets {
        body.extend_from_slice(&o.to_le_bytes());
        body.extend_from_slice(&[0; 8]);
    }
    chunk(b"indx", &body)
}

/// A file of video streams, each with a super index pointing at the standard index chunks
/// `per_stream` names (places in `chunks`, each chunk's entry count), the chunks in its `movi`
/// list.
fn super_indexed(per_stream: &[Vec<usize>], chunks: &[u32]) -> Vec<u8> {
    let ix: Vec<Vec<u8>> = chunks.iter().map(|&n| standard_chunk(n)).collect();
    let build = |offsets: &dyn Fn(usize) -> u64| {
        let headers: Vec<Vec<u8>> = per_stream
            .iter()
            .map(|places| {
                let list: Vec<u64> = places.iter().map(|&p| offsets(p)).collect();
                video(b"MJPG", 1, &[super_index(&list)])
            })
            .collect();
        file(&headers, &ix, &[])
    };
    let first = (find(&build(&|_| 0), b"movi") + 4) as u64;
    let mut starts = vec![first];
    for c in &ix {
        let next = starts.last().unwrap() + c.len() as u64;
        starts.push(next);
    }
    build(&|p| starts[p])
}

#[test]
fn refuses_super_indexes_pointing_at_one_standard_index_twice() {
    // Ten entries of each of three streams at one chunk of a hundred entries: 3,000 entries
    // from 900 bytes, were each read.
    let data = super_indexed(&[vec![0; 10], vec![0; 10], vec![0; 10]], &[100]);
    let index = index_of(&data);
    assert_eq!(index.kind, IndexKind::Scanned);
    assert!(index.streams.iter().all(Vec::is_empty));
}

#[test]
fn holds_every_streams_opendml_entries_within_the_limits_together() {
    // Two streams, each its own chunk of 3 entries: 6 in all, past a limit of 5 though each
    // stream's 3 are within it.
    let data = super_indexed(&[vec![0], vec![1]], &[3, 3]);
    let limits = Limits {
        max_elements: 5,
        ..Limits::default()
    };
    let avi = read(data.as_slice(), &limits).unwrap();
    assert!(matches!(
        read_index(data.as_slice(), &avi, &limits),
        Err(Error::TooLarge { .. })
    ));
    let index = read_index(data.as_slice(), &avi, &Limits::default()).unwrap();
    assert_eq!(index.kind, IndexKind::OpenDml);
    assert_eq!((index.streams[0].len(), index.streams[1].len()), (3, 3));
}

#[test]
fn opendml_indexes_listing_nothing_give_way_to_idx1() {
    // A super index without entries in use, beside a good idx1.
    let data = indexed(false);
    let headers = [
        video(b"XVID", 2, &[super_index(&[])]),
        list(
            b"LIST",
            b"strl",
            &[
                crate::testing::strh(b"auds", 1, 8000, 2, 2),
                crate::testing::wave(1, 1, 8000, 2, 16, &[]),
                super_index(&[]),
            ],
        ),
    ];
    let movi_items = [
        chunk(b"00dc", b"key!"),
        chunk(b"01wb", b"pcm"),
        chunk(b"00dc", b"p"),
    ];
    let idx = data[find(&data, b"idx1")..].to_vec();
    let with_empty = file(&headers, &movi_items, &[idx]);
    let index = index_of(&with_empty);
    assert_eq!(index.kind, IndexKind::Idx1);
    assert_eq!((index.streams[0].len(), index.streams[1].len()), (2, 1));
}

#[test]
fn walks_past_damaged_data_to_the_next_data_chunk() {
    let mut garbage = b"\x01\x02junk without a header".to_vec();
    garbage.extend(chunk(b"00dc", b"after"));
    let mut data = file(&[video(b"MJPG", 3, &[])], &[chunk(b"00dc", b"before")], &[]);
    // The damage sits inside the movi list, after its first chunk.
    let movi_end = data.len();
    data.extend_from_slice(&garbage);
    let grow = garbage.len() as u32;
    for at in [4, find(&data, b"movi") - 4] {
        let size = u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) + grow;
        data[at..at + 4].copy_from_slice(&size.to_le_bytes());
    }
    assert_eq!(&data[movi_end..movi_end + 2], b"\x01\x02");
    let index = index_of(&data);
    let found: Vec<&[u8]> = index.streams[0]
        .iter()
        .map(|e| &data[e.offset as usize..][..e.size as usize])
        .collect();
    assert_eq!(found, [&b"before"[..], &b"after"[..]]);
}

/// Twelve frames of 20 bytes, and their `idx1` once `edit` changed its entries.
fn twelve(edit: impl Fn(usize, &mut (&[u8; 4], u32, u32, u32)) -> bool) -> Vec<u8> {
    let frames: Vec<Vec<u8>> = (0..12).map(|n| chunk(b"00dc", &[n; 20])).collect();
    let mut entries = Vec::new();
    for n in 0..12 {
        let mut entry = (b"00dc", 0x10, 4 + 28 * n as u32, 20);
        if edit(n, &mut entry) {
            entries.push(entry);
        }
    }
    file(&[video(b"MJPG", 12, &[])], &frames, &[idx1(&entries)])
}

#[test]
fn an_index_wrong_from_part_way_on_gives_way_to_a_walk_of_the_data() {
    let right = index_of(&twelve(|_, _| true));
    assert_eq!(right.kind, IndexKind::Idx1);
    let places = |index: &Index| -> Vec<(u64, u32)> {
        let entries = index.streams[0].iter();
        entries.map(|e| (e.offset, e.size)).collect()
    };
    type Edit = fn(usize, &mut (&[u8; 4], u32, u32, u32)) -> bool;
    let edits: [(&str, Edit); 4] = [
        ("moved", |n, e| {
            e.2 += if n > 6 { 2 } else { 0 };
            true
        }),
        ("cut", |n, e| {
            e.3 -= if n > 6 { 4 } else { 0 };
            true
        }),
        ("another stream's", |n, e| {
            e.2 = if n > 6 { 0 } else { e.2 };
            true
        }),
        ("ended early", |n, _| n < 7),
    ];
    for (how, edit) in edits {
        let index = index_of(&twelve(edit));
        assert_eq!(index.kind, IndexKind::Scanned, "{how}");
        // The walk shifts nothing: a shorter index comes after the data.
        assert_eq!(places(&index), places(&right), "{how}");
    }
}

#[test]
fn an_index_that_lists_more_than_a_walk_finds_is_kept() {
    // The third chunk's size runs past the file, where a walk ends.
    let mut data = twelve(|_, _| true);
    let at = find(&data, b"movi") + 4 + 2 * 28 + 4;
    data[at..at + 4].copy_from_slice(&0x7FFF_FFFFu32.to_le_bytes());
    let index = index_of(&data);
    assert_eq!((index.kind, index.streams[0].len()), (IndexKind::Idx1, 12));
}

#[test]
fn an_index_that_leaves_a_stream_out_gives_way_to_a_walk_of_the_data() {
    let streams = [video(b"MJPG", 2, &[]), pcm(4)];
    let data = [
        chunk(b"00dc", b"one!"),
        chunk(b"01wb", b"sound..."),
        chunk(b"00dc", b"two!"),
    ];
    let entries = [(b"00dc", 0x10, 4, 4), (b"00dc", 0x10, 32, 4)];
    let index = index_of(&file(&streams, &data, &[idx1(&entries)]));
    assert_eq!(index.kind, IndexKind::Scanned);
    assert_eq!((index.streams[0].len(), index.streams[1].len()), (2, 1));
}
