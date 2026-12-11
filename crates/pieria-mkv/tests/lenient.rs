//! Files with a malformed optional element (a value of the wrong length, a child cut short) in a
//! track's picture or in a block's additions still read, walk and copy: the element is dropped,
//! as nothing needs it to read the file. Built byte by byte here, with the IDs RFC 9559 gives
//! them, so the same inputs read the same through any version of the reader.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::io::Cursor;
use std::ops::ControlFlow;

use pieria_core::Limits;
use pieria_mkv::{copy, each_frame, first_frames, keyframe_timestamps, read};

/// An element: its ID, an eight-byte size, and its body.
fn el(id: u32, body: &[u8]) -> Vec<u8> {
    let mut out: Vec<u8> = id
        .to_be_bytes()
        .into_iter()
        .skip_while(|b| *b == 0)
        .collect();
    out.push(0x01);
    out.extend_from_slice(&(body.len() as u64).to_be_bytes()[1..]);
    out.extend_from_slice(body);
    out
}

fn uint(id: u32, value: u8) -> Vec<u8> {
    el(id, &[value])
}

/// A video track numbered 1 whose picture holds `picture` beside its size, and whose entry
/// holds `entry` beside its number, type and codec; then an audio track numbered 2.
fn tracks(picture: &[u8], entry: &[u8]) -> Vec<u8> {
    let video = [uint(0xB0, 64), uint(0xBA, 48), picture.to_vec()].concat();
    let first = [
        uint(0xD7, 1),
        uint(0x73C5, 1),
        uint(0x83, 1),
        el(0x86, b"V_TEST"),
        el(0xE0, &video),
        entry.to_vec(),
    ]
    .concat();
    let audio = el(
        0xE1,
        &[el(0xB5, &48_000f64.to_be_bytes()), uint(0x9F, 2)].concat(),
    );
    let second = [
        uint(0xD7, 2),
        uint(0x73C5, 2),
        uint(0x83, 2),
        el(0x86, b"A_TEST"),
        audio,
    ]
    .concat();
    el(0x1654_AE6B, &[el(0xAE, &first), el(0xAE, &second)].concat())
}

fn file(tracks: &[u8], blocks: &[u8]) -> Vec<u8> {
    let header = el(
        0x1A45_DFA3,
        &[el(0x4282, b"matroska"), uint(0x4287, 4), uint(0x4285, 2)].concat(),
    );
    let info = el(0x1549_A966, &el(0x2A_D7B1, &1_000_000u32.to_be_bytes()));
    let cluster = el(0x1F43_B675, &[uint(0xE7, 0), blocks.to_vec()].concat());
    [
        header,
        el(0x1853_8067, &[info, tracks.to_vec(), cluster].concat()),
    ]
    .concat()
}

/// A SimpleBlock of `track` at `time`, a keyframe.
fn simple(track: u8, time: u8, data: &[u8]) -> Vec<u8> {
    el(0xA3, &[&[0x80 | track, 0, time, 0x80][..], data].concat())
}

/// A BlockGroup of track 1 at `time` holding a Block and `more` beside it.
fn group(track: u8, time: u8, data: &[u8], more: &[u8]) -> Vec<u8> {
    let block = el(0xA1, &[&[0x80 | track, 0, time, 0][..], data].concat());
    el(0xA0, &[block, more.to_vec()].concat())
}

/// The plain blocks every file below carries: a key frame of each track.
fn plain() -> Vec<u8> {
    [simple(1, 0, b"key"), simple(2, 0, b"tone")].concat()
}

/// Reads `data`, walks every frame of both tracks, finds track 1's keyframes, reads the first
/// frames, and copies it: what went wrong, if anything did, or the number of frames found.
fn reads_walks_and_copies(data: &[u8]) -> Result<usize, String> {
    let limits = Limits::default();
    let mkv = read(data, &limits).map_err(|e| format!("read: {e}"))?;
    let mut count = 0;
    each_frame(data, &mkv, &[1, 2], None, &limits, |_| {
        count += 1;
        Ok(ControlFlow::Continue(()))
    })
    .map_err(|e| format!("each_frame: {e}"))?;
    keyframe_timestamps(data, &mkv, 1, &limits).map_err(|e| format!("keyframes: {e}"))?;
    let first = first_frames(data, &mkv, &[1, 2], 9, &limits).map_err(|e| format!("first: {e}"))?;
    if first.len() != count {
        return Err(format!("{} first frames of {count}", first.len()));
    }
    let out = copy(data, &mkv, Cursor::new(Vec::new()), &limits)
        .map_err(|e| format!("copy: {e}"))?
        .into_inner();
    let again = read(&out[..], &limits).map_err(|e| format!("the copy: {e}"))?;
    if again.tracks.len() != 2 {
        return Err("the copy lost a track".to_owned());
    }
    Ok(count)
}

/// Every case of `cases` that doesn't read, walk and copy to `frames` frames, with why.
fn failures(cases: Vec<(&str, Vec<u8>)>, frames: usize) -> Vec<String> {
    cases
        .into_iter()
        .filter_map(|(name, data)| match reads_walks_and_copies(&data) {
            Ok(n) if n == frames => None,
            Ok(n) => Some(format!("{name}: {n} frames")),
            Err(e) => Some(format!("{name}: {e}")),
        })
        .collect()
}

#[test]
fn a_malformed_optional_element_of_a_tracks_picture_is_dropped() {
    let colour = |children: &[u8]| el(0x55B0, children);
    let projection = |children: &[u8]| el(0x7670, children);
    let cases: [(&str, Vec<u8>, Vec<u8>); 9] = [
        (
            "a three-byte LuminanceMax",
            colour(&el(0x55D0, &el(0x55D9, &[0x44, 0x7A, 0x00]))),
            Vec::new(),
        ),
        (
            "a MasteringMetadata child cut short",
            colour(&el(0x55D0, &[0x55, 0xD9, 0x88])),
            Vec::new(),
        ),
        ("a nine-byte StereoMode", el(0x53B8, &[0; 9]), Vec::new()),
        (
            "a two-byte ProjectionPoseYaw",
            projection(&el(0x7673, &[0, 0])),
            Vec::new(),
        ),
        (
            "a nine-byte ProjectionType",
            projection(&el(0x7671, &[0; 9])),
            Vec::new(),
        ),
        ("a Projection cut short", projection(&[0xFF]), Vec::new()),
        (
            "a nine-byte ChromaSitingHorz",
            colour(&el(0x55B7, &[0; 9])),
            Vec::new(),
        ),
        (
            "a nine-byte CbSubsamplingVert",
            colour(&el(0x55B6, &[0; 9])),
            Vec::new(),
        ),
        (
            "a nine-byte MaxBlockAdditionID",
            Vec::new(),
            el(0x55EE, &[0; 9]),
        ),
    ];
    let files = cases
        .into_iter()
        .map(|(name, picture, entry)| (name, file(&tracks(&picture, &entry), &plain())))
        .collect();
    assert_eq!(failures(files, 2), Vec::<String>::new());
}

#[test]
fn malformed_block_additions_are_dropped() {
    let more = |children: &[u8]| el(0x75A1, &el(0xA6, children));
    let cases: [(&str, Vec<u8>); 4] = [
        (
            "a nine-byte BlockAddID",
            group(
                1,
                10,
                b"delta",
                &more(&[el(0xEE, &[0; 9]), el(0xA5, b"x")].concat()),
            ),
        ),
        (
            "BlockAdditions cut short",
            group(1, 10, b"delta", &el(0x75A1, &[0xA6, 0x88])),
        ),
        (
            "a group without a block, with malformed additions",
            [
                el(0xA0, &el(0x75A1, &[0xA6, 0x88])),
                simple(1, 20, b"after"),
            ]
            .concat(),
        ),
        (
            "malformed additions on another track",
            group(
                2,
                10,
                b"tone",
                &more(&[el(0xEE, &[0; 9]), el(0xA5, b"x")].concat()),
            ),
        ),
    ];
    // Each file holds the two plain frames and one more.
    let files = cases
        .into_iter()
        .map(|(name, blocks)| (name, file(&tracks(&[], &[]), &[plain(), blocks].concat())))
        .collect();
    assert_eq!(failures(files, 3), Vec::<String>::new());
}
