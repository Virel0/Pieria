//! Copies chosen tracks of a Matroska test file through [`pieria_mkv::copy_tracks`]: the copy has
//! those tracks alone, in the order given, with their numbers, UIDs and frames, every chapter and
//! attachment, and the tags that still name something in it.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::io::Cursor;
use std::ops::ControlFlow;
use std::path::Path;

use pieria_core::{Error, Limits};
use pieria_mkv::{Frame, Matroska, WriteError, copy_tracks, each_frame, read};

fn bytes(name: &str) -> Vec<u8> {
    std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join(name)).unwrap()
}

fn frames(data: &[u8], mkv: &Matroska, numbers: &[u64]) -> Vec<Frame> {
    let mut out = Vec::new();
    each_frame(data, mkv, numbers, None, &Limits::default(), |f| {
        out.push(f);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    out
}

#[test]
fn a_copy_of_chosen_tracks_keeps_them_alone() {
    let limits = Limits::default();
    // H.264 video (1), AAC audio (2) and SubRip subtitles (3), an attachment, chapters, a tag
    // for the file and one for each track.
    let data = bytes("tests/files/h264-aac-srt.mkv");
    let mkv = read(&data[..], &limits).unwrap();
    let out = copy_tracks(&data[..], &mkv, &[1, 3], Cursor::new(Vec::new()), &limits)
        .unwrap()
        .into_inner();
    let copy = read(&out[..], &limits).unwrap();
    let kept: Vec<_> = mkv.tracks.iter().filter(|t| t.number != 2).collect();
    assert_eq!(copy.tracks.len(), 2);
    for (copied, source) in copy.tracks.iter().zip(&kept) {
        assert_eq!(copied.number, source.number);
        assert_eq!(copied.uid, source.uid);
        assert_eq!(copied.codec_id, source.codec_id);
    }
    assert_eq!(frames(&out, &copy, &[1, 3]), frames(&data, &mkv, &[1, 3]));
    assert_eq!(copy.chapters, mkv.chapters);
    assert_eq!(copy.attachments.len(), mkv.attachments.len());
    let audio_uid = mkv.tracks[1].uid.unwrap();
    let named: Vec<&Vec<u64>> = mkv.tags.iter().map(|t| &t.track_uids).collect();
    assert!(named.iter().any(|uids| uids.contains(&audio_uid)));
    assert_eq!(copy.tags.len(), mkv.tags.len() - 1);
    assert!(copy.tags.iter().all(|t| !t.track_uids.contains(&audio_uid)));
    assert_eq!(copy.tags[0], mkv.tags[0]);
}

#[test]
fn a_track_the_file_doesnt_have_is_refused() {
    let limits = Limits::default();
    let data = bytes("tests/files/h264-aac-srt.mkv");
    let mkv = read(&data[..], &limits).unwrap();
    let refused = copy_tracks(&data[..], &mkv, &[1, 9], Cursor::new(Vec::new()), &limits);
    assert!(matches!(
        refused,
        Err(WriteError::Input(Error::Invalid { .. }))
    ));
}

#[test]
fn chosen_tracks_are_listed_in_the_order_given() {
    let limits = Limits::default();
    let data = bytes("tests/files/h264-aac-srt.mkv");
    let mkv = read(&data[..], &limits).unwrap();
    let out = copy_tracks(
        &data[..],
        &mkv,
        &[3, 1, 2],
        Cursor::new(Vec::new()),
        &limits,
    )
    .unwrap()
    .into_inner();
    let copy = read(&out[..], &limits).unwrap();
    let numbers: Vec<u64> = copy.tracks.iter().map(|t| t.number).collect();
    assert_eq!(numbers, [3, 1, 2]);
    assert_eq!(
        frames(&out, &copy, &[1, 2, 3]),
        frames(&data, &mkv, &[1, 2, 3])
    );
    // A track named twice is refused.
    let twice = copy_tracks(&data[..], &mkv, &[1, 1], Cursor::new(Vec::new()), &limits);
    assert!(matches!(
        twice,
        Err(WriteError::Input(Error::Invalid { .. }))
    ));
}

#[test]
fn a_tag_naming_a_track_the_file_doesnt_have_stays() {
    let limits = Limits::default();
    let data = bytes("tests/files/h264-aac-srt.mkv");
    let mut mkv = read(&data[..], &limits).unwrap();
    // A tag for a UID no track has, as a fuzzed file held: a whole copy keeps it as it is, and
    // so does a copy of some tracks.
    let mut dangling = mkv.tags[1].clone();
    dangling.track_uids = vec![12_345];
    mkv.tags.push(dangling.clone());
    for numbers in [&[1, 2, 3][..], &[1]] {
        let out = copy_tracks(&data[..], &mkv, numbers, Cursor::new(Vec::new()), &limits)
            .unwrap()
            .into_inner();
        let copy = read(&out[..], &limits).unwrap();
        assert!(copy.tags.contains(&dangling), "{numbers:?}");
    }
}
