use std::ops::ControlFlow;

use pieria_core::{Error, Limits};

use crate::testing::{el, master, text, uint as u};
use crate::{Matroska, each_frame, ids, keyframe_timestamps, keyframes_cluster, read};

/// A cluster at `time` with a keyframe of track 1 and a frame after it, 100 bytes each.
fn cluster(time: u8) -> Vec<u8> {
    let block = |after: u8, flags: u8| {
        let head = [0x81, 0, after, flags];
        el(ids::SIMPLE_BLOCK, &[&head[..], &[after; 100]].concat())
    };
    let time = u(ids::CLUSTER_TIMESTAMP, u64::from(time));
    master(ids::CLUSTER, &[time, block(0, 0x80), block(10, 0)])
}

/// A file of four clusters without cues; the offset each starts at, and the file's length.
fn file() -> (Vec<u8>, Vec<usize>) {
    let head = master(ids::EBML, &[text(ids::DOC_TYPE, "webm")]);
    let track = [
        u(ids::TRACK_NUMBER, 1),
        u(ids::TRACK_TYPE, 1),
        text(ids::CODEC_ID, "V_VP9"),
    ];
    let mut children = vec![
        master(ids::INFO, &[u(ids::TIMESTAMP_SCALE, 1_000_000)]),
        master(ids::TRACKS, &[master(ids::TRACK_ENTRY, &track)]),
    ];
    // The segment's ID and size take 12 bytes.
    let mut at = head.len() + 12 + children.iter().map(Vec::len).sum::<usize>();
    let mut starts = Vec::new();
    for time in [0, 20, 40, 60] {
        starts.push(at);
        let cluster = cluster(time);
        at += cluster.len();
        children.push(cluster);
    }
    ([head, master(ids::SEGMENT, &children)].concat(), starts)
}

/// How many frames of track 1 `file` gives, and how it ends.
fn frames(file: &[u8], mkv: &Matroska) -> (usize, Result<(), Error>) {
    let mut n = 0;
    let ended = each_frame(file, mkv, &[1], None, &Limits::default(), |f| {
        assert_eq!(f.data.len(), 100, "only whole frames");
        n += 1;
        Ok(ControlFlow::Continue(()))
    });
    (n, ended)
}

#[test]
fn a_file_cut_anywhere_gives_its_whole_frames_and_says_it_was_cut() {
    let (whole, starts) = file();
    let limits = Limits::default();
    let mkv = read(&whole[..], &limits).unwrap();
    let (n, ended) = frames(&whole, &mkv);
    assert_eq!((n, &ended), (8, &Ok(())));
    assert_eq!(mkv.cut_short(&whole[..], &ended), None, "a whole file");

    let mut last = 0;
    // Up to the first cluster's size, nothing says there is one.
    for len in starts[0] + 12..whole.len() {
        let cut = &whole[..len];
        let mkv = read(cut, &limits).unwrap();
        let (n, ended) = frames(cut, &mkv);
        assert_eq!(
            mkv.cut_short(cut, &ended),
            Some(len as u64),
            "cut at {len}: {ended:?}"
        );
        assert!(
            n >= last,
            "cut at {len}: never fewer frames than a shorter file"
        );
        last = n;
        let keys = keyframe_timestamps(cut, &mkv, 1, &limits).unwrap();
        assert_eq!(
            keys.len(),
            n.div_ceil(2),
            "cut at {len}: the keyframes it holds"
        );
    }
    assert_eq!(last, 7, "all but the frame the last byte belongs to");
}

#[test]
fn a_size_that_runs_past_the_end_of_a_whole_file_isnt_a_cut() {
    let (mut whole, starts) = file();
    // The second cluster says it's far longer than the file; the segment's size stands.
    whole[starts[1] + 7] = 0x10;
    let mkv = read(&whole[..], &Limits::default()).unwrap();
    let (_, ended) = frames(&whole, &mkv);
    assert!(ended.is_err());
    assert_eq!(mkv.cut_short(&whole[..], &ended), None);
}

/// In a recording that doesn't say how long it is, a cluster that claims those after it.
#[test]
fn a_cluster_inside_another_is_damage() {
    let (mut whole, starts) = file();
    whole[starts[1] + 7] = 0x10;
    // The segment's size, 8 bytes after its ID.
    let id = whole.windows(4).position(|w| w == [0x18, 0x53, 0x80, 0x67]);
    let size = id.unwrap() + 4;
    whole[size..size + 8].copy_from_slice(&[1, 255, 255, 255, 255, 255, 255, 255]);
    let mkv = read(&whole[..], &Limits::default()).unwrap();
    assert_eq!(mkv.segment_end, None);
    let (n, ended) = frames(&whole, &mkv);
    assert_eq!(n, 4, "up to the cluster it hides");
    assert!(matches!(ended, Err(Error::Invalid { .. })), "{ended:?}");
    assert_eq!(mkv.cut_short(&whole[..], &ended), None);
}

#[test]
fn another_error_isnt_a_cut() {
    let (whole, starts) = file();
    let cut = &whole[..starts[2]];
    let mkv = read(cut, &Limits::default()).unwrap();
    let invalid = Err(Error::Invalid { at: 9, what: "x" });
    assert_eq!(mkv.cut_short(cut, &invalid), None);
    let sooner = Err(Error::Truncated { at: 9 });
    assert_eq!(mkv.cut_short(cut, &sooner), None, "not at the file's end");
}

#[test]
fn finds_a_keyframes_cluster_without_cues() {
    let (whole, starts) = file();
    let limits = Limits::default();
    let cut = &whole[..starts[3] + 60];
    let mkv = read(cut, &limits).unwrap();
    let at = |time| keyframes_cluster(cut, &mkv, 1, time, &limits).unwrap();
    assert_eq!(at(20), Some(starts[1] as u64));
    assert_eq!(at(40), Some(starts[2] as u64));
    assert_eq!(at(30), None, "a frame that isn't a keyframe");
    assert_eq!(at(60), None, "a keyframe the file doesn't hold whole");
}
