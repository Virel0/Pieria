use super::*;
use crate::read;
use crate::testing::{el, master, text, uint as u};

/// Three frames of 800, 500 and 1000 bytes, as RFC 9559's lacing examples use.
fn three() -> Vec<u8> {
    [vec![1; 800], vec![2; 500], vec![3; 1000]].concat()
}

fn sizes(frames: &[&[u8]]) -> Vec<usize> {
    frames.iter().map(|f| f.len()).collect()
}

#[test]
fn reads_each_lacing_as_the_rfcs_examples_lay_it_out() {
    // Xiph (table 36): 255;255;255;35 and 255;245.
    let xiph = [&[0x02, 0xFF, 0xFF, 0xFF, 0x23, 0xFF, 0xF5][..], &three()].concat();
    assert_eq!(sizes(&frames(&xiph, 1, 0).unwrap()), [800, 500, 1000]);
    // EBML (table 38): 800 as 0x4320, then -300 as 0x5ED3.
    let ebml = [&[0x02, 0x43, 0x20, 0x5E, 0xD3][..], &three()].concat();
    let f = frames(&ebml, 3, 0).unwrap();
    assert_eq!(sizes(&f), [800, 500, 1000]);
    assert!(
        f[1].iter().all(|&b| b == 2),
        "the frames split where the sizes say"
    );
    // Fixed-size (table 39): three of 800.
    let fixed = [&[0x02][..], &[7; 2400]].concat();
    assert_eq!(sizes(&frames(&fixed, 2, 0).unwrap()), [800, 800, 800]);
    // None.
    assert_eq!(sizes(&frames(&[9; 10], 0, 0).unwrap()), [10]);
}

#[test]
fn refuses_laces_that_dont_fit() {
    assert!(
        frames(&[0x02, 0x43, 0x20, 0x5E, 0xD3, 1, 2], 3, 0).is_err(),
        "too short"
    );
    assert!(
        frames(&[0x01, 1, 2, 3], 2, 0).is_err(),
        "3 bytes in 2 fixed frames"
    );
    assert!(
        frames(&[0x02, 0x81, 0x80], 3, 0).is_err(),
        "a size below zero"
    );
    assert!(
        frames(&[0x01, 0xFF, 0xFF], 1, 0).is_err(),
        "a Xiph size cut short"
    );
    assert!(frames(&[], 1, 0).is_err());
}

#[test]
fn reads_block_headers_with_one_and_two_byte_track_numbers() {
    assert_eq!(
        block_header(&[0x81, 0xFF, 0xEB, 0x80], 0).unwrap(),
        (1, -21, 0x80, 4)
    );
    assert_eq!(
        block_header(&[0x40, 0x81, 0x00, 0x2A, 0x06], 0).unwrap(),
        (129, 42, 0x06, 5)
    );
    assert!(block_header(&[0x81, 0x00], 0).is_err());
}

pub(crate) fn ebml_header() -> Vec<u8> {
    master(
        ids::EBML,
        &[text(ids::DOC_TYPE, "matroska"), u(ids::DOC_TYPE_VERSION, 4)],
    )
}

/// Track 1, video; track 2, audio whose frames had the bytes `0B 77` stripped from their start.
pub(crate) fn tracks() -> Vec<u8> {
    let video = master(
        ids::TRACK_ENTRY,
        &[
            u(ids::TRACK_NUMBER, 1),
            u(ids::TRACK_TYPE, 1),
            text(ids::CODEC_ID, "V_AV1"),
        ],
    );
    let stripping = master(
        ids::CONTENT_ENCODINGS,
        &[master(
            ids::CONTENT_ENCODING,
            &[
                u(ids::CONTENT_ENCODING_SCOPE, 1),
                u(ids::CONTENT_ENCODING_TYPE, 0),
                master(
                    ids::CONTENT_COMPRESSION,
                    &[
                        u(ids::CONTENT_COMP_ALGO, 3),
                        el(ids::CONTENT_COMP_SETTINGS, &[0x0B, 0x77]),
                    ],
                ),
            ],
        )],
    );
    let audio = master(
        ids::TRACK_ENTRY,
        &[
            u(ids::TRACK_NUMBER, 2),
            u(ids::TRACK_TYPE, 2),
            text(ids::CODEC_ID, "A_AC3"),
            stripping,
        ],
    );
    master(ids::TRACKS, &[video, audio])
}

pub(crate) fn simple(track: u8, relative: i16, flags: u8, data: &[u8]) -> Vec<u8> {
    let t = relative.to_be_bytes();
    el(
        ids::SIMPLE_BLOCK,
        &[&[0x80 | track, t[0], t[1], flags][..], data].concat(),
    )
}

pub(crate) fn group(track: u8, relative: i16, references: bool, data: &[u8]) -> Vec<u8> {
    let t = relative.to_be_bytes();
    let block = el(
        ids::BLOCK,
        &[&[0x80 | track, t[0], t[1], 0][..], data].concat(),
    );
    let mut children = vec![block];
    if references {
        children.push(u(ids::REFERENCE_BLOCK, 1));
    }
    master(ids::BLOCK_GROUP, &children)
}

/// A file with two clusters, the second of unknown size as a live recording writes it, and
/// after the segment's end: [`open_file`] puts it inside.
pub(crate) fn file() -> Vec<u8> {
    let info = master(ids::INFO, &[u(ids::TIMESTAMP_SCALE, 1_000_000)]);
    let first = master(
        ids::CLUSTER,
        &[
            u(ids::CLUSTER_TIMESTAMP, 1000),
            simple(1, 0, 0x80, b"key"),
            simple(2, -5, 0x80, &[0x01, 0x02]),
            group(1, 40, true, b"delta"),
            // Two audio frames laced (fixed size) into one block.
            simple(2, 30, 0x84, &[0x01, 0xAA, 0xBB]),
        ],
    );
    let mut second = vec![0x1F, 0x43, 0xB6, 0x75, 0xFF];
    second.extend(u(ids::CLUSTER_TIMESTAMP, 2000));
    second.extend(group(1, 0, false, b"key2"));
    second.extend(simple(1, 40, 0x00, b"delta2"));
    let segment = master(ids::SEGMENT, &[info, tracks(), first]);
    [ebml_header(), segment, second].concat()
}

/// [`file`] with its segment's size made unknown, so the second cluster belongs to it.
pub(crate) fn open_file() -> Vec<u8> {
    let full = file();
    let at = full
        .windows(4)
        .position(|w| w == [0x18, 0x53, 0x80, 0x67])
        .unwrap();
    let mut out = full[..at + 4].to_vec();
    out.extend_from_slice(&[0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);
    out.extend_from_slice(&full[at + 12..]);
    out
}

#[test]
fn reads_the_first_frames_of_each_track_with_stripped_headers_put_back() {
    let data = open_file();
    let mkv = read(data.as_slice(), &Limits::default()).unwrap();
    let got = first_frames(data.as_slice(), &mkv, &[1, 2], 2, &Limits::default()).unwrap();
    let summary: Vec<_> = got
        .iter()
        .map(|f| (f.track, f.timestamp, f.keyframe, f.data.clone()))
        .collect();
    assert_eq!(
        summary,
        [
            (1, 1000, true, b"key".to_vec()),
            (2, 995, true, vec![0x0B, 0x77, 0x01, 0x02]),
            (1, 1040, false, b"delta".to_vec()),
            (2, 1030, true, vec![0x0B, 0x77, 0xAA]),
        ]
    );
}

#[test]
fn finds_every_keyframe_across_clusters_of_known_and_unknown_size() {
    let data = open_file();
    let mkv = read(data.as_slice(), &Limits::default()).unwrap();
    let keys = keyframe_timestamps(data.as_slice(), &mkv, 1, &Limits::default()).unwrap();
    assert_eq!(keys, [1000, 2000]);
    let audio = keyframe_timestamps(data.as_slice(), &mkv, 2, &Limits::default()).unwrap();
    assert_eq!(audio, [995, 1030]);
}

#[test]
fn refuses_a_block_before_its_clusters_timestamp() {
    let info = master(ids::INFO, &[u(ids::TIMESTAMP_SCALE, 1_000_000)]);
    let cluster = master(ids::CLUSTER, &[simple(1, 0, 0x80, b"x")]);
    let data = [
        ebml_header(),
        master(ids::SEGMENT, &[info, tracks(), cluster]),
    ]
    .concat();
    let mkv = read(data.as_slice(), &Limits::default()).unwrap();
    assert!(keyframe_timestamps(data.as_slice(), &mkv, 1, &Limits::default()).is_err());
}

#[test]
fn gives_a_block_groups_discard_padding() {
    let block = el(ids::BLOCK, &[0x82, 0, 10, 0, 0x0B, 0x77]);
    let padded = master(
        ids::BLOCK_GROUP,
        &[block, el(ids::DISCARD_PADDING, &[0x3D, 0x09, 0x00])],
    );
    let info = master(ids::INFO, &[u(ids::TIMESTAMP_SCALE, 1_000_000)]);
    let cluster = master(
        ids::CLUSTER,
        &[
            u(ids::CLUSTER_TIMESTAMP, 0),
            simple(2, 0, 0x80, &[1]),
            padded,
        ],
    );
    let data = [
        ebml_header(),
        master(ids::SEGMENT, &[info, tracks(), cluster]),
    ]
    .concat();
    let mkv = read(data.as_slice(), &Limits::default()).unwrap();
    let got = first_frames(data.as_slice(), &mkv, &[2], 2, &Limits::default()).unwrap();
    let padding: Vec<_> = got.iter().map(|f| f.discard_padding).collect();
    assert_eq!(padding, [None, Some(4_000_000)]);
}

/// A file of one cluster holding `blocks`, after [`tracks`].
fn one_cluster(blocks: Vec<Vec<u8>>) -> Vec<u8> {
    let info = master(ids::INFO, &[u(ids::TIMESTAMP_SCALE, 1_000_000)]);
    let mut children = vec![u(ids::CLUSTER_TIMESTAMP, 0)];
    children.extend(blocks);
    let cluster = master(ids::CLUSTER, &children);
    [
        ebml_header(),
        master(ids::SEGMENT, &[info, tracks(), cluster]),
    ]
    .concat()
}

fn block_more(id: Option<u64>, data: &[u8]) -> Vec<u8> {
    let mut children = Vec::new();
    if let Some(id) = id {
        children.push(u(ids::BLOCK_ADD_ID, id));
    }
    children.push(el(ids::BLOCK_ADDITIONAL, data));
    master(ids::BLOCK_MORE, &children)
}

#[test]
fn gives_a_block_groups_additions_with_its_first_frame() {
    // Three frames laced with fixed sizes, carrying an alpha channel (ID 1 by default) and
    // HDR10+ metadata (ID 4).
    let block = el(ids::BLOCK, &[0x81, 0, 0, 0x04, 0x02, 7, 7, 8, 8, 9, 9]);
    let additions = master(
        ids::BLOCK_ADDITIONS,
        &[block_more(None, b"alpha"), block_more(Some(4), b"T.35")],
    );
    let data = one_cluster(vec![
        master(ids::BLOCK_GROUP, &[block, additions]),
        simple(1, 40, 0x00, b"plain"),
    ]);
    let mkv = read(data.as_slice(), &Limits::default()).unwrap();
    let expected = vec![
        BlockMore {
            id: 1,
            data: b"alpha".to_vec(),
        },
        BlockMore {
            id: 4,
            data: b"T.35".to_vec(),
        },
    ];
    let got = first_frames(data.as_slice(), &mkv, &[1], 9, &Limits::default()).unwrap();
    let additions: Vec<_> = got.iter().map(|f| f.additions.clone()).collect();
    assert_eq!(
        additions,
        [expected.clone(), Vec::new(), Vec::new(), Vec::new()]
    );
    let mut walked = Vec::new();
    crate::each_frame(data.as_slice(), &mkv, &[1], None, &Limits::default(), |f| {
        walked.push(f.additions);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    assert_eq!(walked, [expected, Vec::new(), Vec::new(), Vec::new()]);
}

#[test]
fn keeps_block_additions_within_the_limits() {
    let group = |mores: Vec<Vec<u8>>| {
        let block = el(ids::BLOCK, &[0x81, 0, 0, 0, 1]);
        one_cluster(vec![master(
            ids::BLOCK_GROUP,
            &[block, master(ids::BLOCK_ADDITIONS, &mores)],
        )])
    };
    let walk = |data: &[u8], limits: &Limits| {
        let mkv = read(data, &Limits::default()).unwrap();
        let mut count = 0;
        crate::each_frame(data, &mkv, &[1], None, limits, |f| {
            count += f.additions.len();
            Ok(ControlFlow::Continue(()))
        })
        .map(|()| count)
    };
    let three = group(vec![block_more(Some(1), b"a"); 3]);
    let two = Limits {
        max_elements: 2,
        ..Limits::default()
    };
    assert_eq!(walk(&three, &Limits::default()), Ok(3));
    assert!(matches!(walk(&three, &two), Err(Error::TooLarge { .. })));
    // Each addition costs its bytes and 32 more against the allocation limit, so ten empty
    // ones, 18 bytes each in the file, cost 320.
    let many = group(vec![block_more(None, b""); 10]);
    let room = |bytes| Limits {
        max_allocation: bytes,
        ..Limits::default()
    };
    assert_eq!(walk(&many, &room(320)), Ok(10));
    assert!(matches!(
        walk(&many, &room(319)),
        Err(Error::TooLarge { .. })
    ));
}

#[test]
fn additions_are_read_only_for_the_frames_handed_out() {
    // Five additions, over a limit of four: only a walk that hands out this block's frame reads
    // them and finds them over the limit.
    let block = el(ids::BLOCK, &[0x81, 0, 0, 0, 1]);
    let group = master(
        ids::BLOCK_GROUP,
        &[
            block,
            master(ids::BLOCK_ADDITIONS, &vec![block_more(Some(1), b"a"); 5]),
        ],
    );
    let data = one_cluster(vec![group, simple(2, 0, 0x80, &[1])]);
    let mkv = read(data.as_slice(), &Limits::default()).unwrap();
    let four = Limits {
        max_elements: 4,
        ..Limits::default()
    };
    assert_eq!(
        keyframe_timestamps(data.as_slice(), &mkv, 1, &four).unwrap(),
        [0]
    );
    let walk = |tracks: &[u64]| {
        crate::each_frame(data.as_slice(), &mkv, tracks, None, &four, |_| {
            Ok(ControlFlow::Continue(()))
        })
    };
    assert_eq!(walk(&[2]), Ok(()));
    assert!(matches!(walk(&[1]), Err(Error::TooLarge { .. })));
    assert!(first_frames(data.as_slice(), &mkv, &[2], 9, &four).is_ok());
    assert!(first_frames(data.as_slice(), &mkv, &[1], 9, &four).is_err());
}

#[test]
fn a_malformed_addition_is_dropped_and_one_cut_short_ends_the_list() {
    let mores = [
        block_more(Some(4), b"kept"),
        block_more(Some(0), b"ID zero"),
        master(ids::BLOCK_MORE, &[u(ids::BLOCK_ADD_ID, 2)]),
        master(
            ids::BLOCK_MORE,
            &[
                el(ids::BLOCK_ADD_ID, &[0; 9]),
                el(ids::BLOCK_ADDITIONAL, b"x"),
            ],
        ),
        block_more(None, b"also kept"),
        vec![0xA6, 0x88],
        block_more(Some(5), b"after the cut"),
    ];
    let block = el(ids::BLOCK, &[0x81, 0, 0, 0, 1]);
    let data = one_cluster(vec![master(
        ids::BLOCK_GROUP,
        &[block, el(ids::BLOCK_ADDITIONS, &mores.concat())],
    )]);
    let mkv = read(data.as_slice(), &Limits::default()).unwrap();
    let got = first_frames(data.as_slice(), &mkv, &[1], 1, &Limits::default()).unwrap();
    let kept: Vec<_> = got[0]
        .additions
        .iter()
        .map(|m| (m.id, m.data.as_slice()))
        .collect();
    assert_eq!(kept, [(4, &b"kept"[..]), (1, &b"also kept"[..])]);
}
