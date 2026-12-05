use std::path::Path;

use super::*;
use crate::frame_len;

/// The test file's frames: each one's place and bytes.
fn frames() -> Vec<(u64, Vec<u8>)> {
    let data =
        std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/5.1.ac3")).unwrap();
    let mut at = 0;
    let mut frames = Vec::new();
    while at < data.len() {
        let len = frame_len(&data[at..]).unwrap();
        frames.push((at as u64, data[at..at + len].to_vec()));
        at += len;
    }
    assert!(frames.len() >= 5);
    frames
}

/// A worker's result for frame `index`, its samples all `mark`, so a frame taken from it shows.
fn ahead(frames: &[(u64, Vec<u8>)], index: usize, after_good: bool, mark: f32) -> Ahead {
    let (place, bytes) = frames[index].clone();
    Ahead {
        place,
        index: index as u64,
        bytes: bytes.clone(),
        after_good,
        frame: Some(Owned {
            samples: vec![mark; 6 * 1536],
            sample_rate: 48_000,
            channels: 6,
            len: 1536,
            layout: Layout {
                acmod: 7,
                lfe: true,
            },
            locations: 0,
            dialnorm: 31,
            dialnorm2: None,
            took: bytes.len(),
        }),
    }
}

#[test]
fn the_calling_thread_takes_only_frames_that_follow_what_it_decoded() {
    let frames = frames();
    let spare = Spare::default();
    let mut runs = vec![Ok(vec![
        ahead(&frames, 0, true, 7.0),
        ahead(&frames, 1, true, 7.0),
        // The worker's frame before this one failed: not taken.
        ahead(&frames, 2, false, 7.0),
        ahead(&frames, 3, true, 7.0),
    ]
    .into_iter())]
    .into_iter();
    let mut threaded = Threaded {
        results: &mut runs,
        spare: &spare,
        run: Vec::new().into_iter(),
        current: None,
        decoder: Decoder::new(Options::default()),
        stale: Vec::new(),
        resync: false,
        last: Last::Nothing,
        done: false,
    };
    let mut decode = |i: usize, data: &[u8]| {
        let (frame, _) = threaded.decode(frames[i].0, data).unwrap();
        frame.audio.samples[0] == 7.0
    };
    assert!(
        decode(0, &frames[0].1),
        "the first frame, from a new decoder"
    );
    assert!(decode(1, &frames[1].1), "right after the first");
    assert!(
        !decode(2, &frames[2].1),
        "decoded after a failure: decoded here"
    );
    assert!(
        decode(3, &frames[3].1),
        "after frame 2, decoded here without an error"
    );
    // Bytes other than the worker's are decoded here, and nothing ahead is left for the last.
    assert!(!decode(4, &frames[4].1));
}

#[test]
fn bytes_other_than_the_workers_are_decoded_here() {
    let frames = frames();
    let spare = Spare::default();
    let mut other = ahead(&frames, 1, true, 7.0);
    other.bytes[10] ^= 1;
    let mut runs = vec![Ok(vec![
        ahead(&frames, 0, true, 7.0),
        other,
        ahead(&frames, 2, true, 7.0),
    ]
    .into_iter())]
    .into_iter();
    let mut threaded = Threaded {
        results: &mut runs,
        spare: &spare,
        run: Vec::new().into_iter(),
        current: None,
        decoder: Decoder::new(Options::default()),
        stale: Vec::new(),
        resync: false,
        last: Last::Nothing,
        done: false,
    };
    let mut marked = |i: usize| {
        let (frame, _) = threaded.decode(frames[i].0, &frames[i].1).unwrap();
        frame.audio.samples[0] == 7.0
    };
    assert!(marked(0));
    assert!(!marked(1), "the bytes differ");
    // Frame 1 decoded here isn't the worker's frame 1, so frame 2 can't follow from it.
    assert!(!marked(2));
    // The frames passed went back for reuse.
    assert_eq!(spare.0.lock().unwrap().len(), 2);
}
