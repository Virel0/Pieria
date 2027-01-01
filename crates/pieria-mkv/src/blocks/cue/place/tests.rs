use super::*;

fn limits() -> Limits {
    Limits::default()
}

fn file() -> &'static [u8] {
    include_bytes!("../../../../tests/files/h264-aac-srt.mkv").as_slice()
}

#[test]
fn a_cue_gives_its_block_alone() {
    let mkv = crate::read(file(), &limits()).unwrap();
    let cues = crate::read_cues(file(), &mkv, &limits()).unwrap();
    let mut all = Vec::new();
    for t in &mkv.tracks {
        crate::each_frame(file(), &mkv, &[t.number], None, &limits(), |f| {
            all.push(f);
            Ok(ControlFlow::Continue(()))
        })
        .unwrap();
    }
    let placed: Vec<_> = cues
        .iter()
        .filter(|c| c.relative_position.is_some())
        .collect();
    assert!(!placed.is_empty());
    for cue in placed {
        let frame = cued_frame(file(), &mkv, cue, &limits()).unwrap().unwrap();
        let same = |f: &&Frame| f.track == cue.track && f.timestamp == frame.timestamp;
        assert_eq!(all.iter().find(same), Some(&frame));
        // One that says too little, or points a little off or at another track, gives nothing.
        for wrong in [
            CuePoint {
                relative_position: None,
                ..*cue
            },
            CuePoint {
                relative_position: Some(1),
                ..*cue
            },
            CuePoint {
                relative_position: Some(u64::MAX),
                ..*cue
            },
            CuePoint {
                time: cue.time + 1,
                ..*cue
            },
            CuePoint { track: 99, ..*cue },
            CuePoint {
                cluster_at: 0,
                ..*cue
            },
            CuePoint {
                cluster_at: u64::MAX,
                ..*cue
            },
            CuePoint {
                cluster_at: cue.cluster_at + 1,
                ..*cue
            },
        ] {
            assert_eq!(cued_frame(file(), &mkv, &wrong, &limits()).unwrap(), None);
        }
    }
}

#[test]
fn the_next_cluster_is_found_from_any_byte() {
    let mkv = crate::read(file(), &limits()).unwrap();
    let first = mkv.first_cluster.unwrap();
    let size = file().len() as u64;
    let all = limits();
    let found = cluster_after(file(), &mkv, 0, size, &all).unwrap();
    assert_eq!(found.map(|c| c.at), Some(first));
    assert_eq!(cluster_after(file(), &mkv, first, 1, &all).unwrap(), found);
    // Past the last one there's none, nor beyond the reach given.
    let mut last = first;
    while let Some(next) = cluster_after(file(), &mkv, last + 1, size, &all).unwrap() {
        assert!(next.at > last && next.time > 0);
        // One follows another, or the cues do.
        assert!(next.end.is_some_and(|end| end > next.at && end <= size));
        last = next.at;
    }
    assert_eq!(cluster_after(file(), &mkv, size, size, &all).unwrap(), None);
}

#[test]
fn bytes_that_only_read_as_a_cluster_are_passed_over() {
    let mkv = crate::read(file(), &limits()).unwrap();
    let first = mkv.first_cluster.unwrap() as usize;
    let size = file().len() as u64;
    let mut bytes = file().to_vec();
    // The ID alone inside the first cluster's first picture, where no cluster starts.
    bytes[first + 200..first + 204].copy_from_slice(&ids::CLUSTER.to_be_bytes());
    let next = cluster_after(file(), &mkv, first as u64 + 1, size, &limits()).unwrap();
    let after = cluster_after(&bytes, &mkv, first as u64 + 1, size, &limits()).unwrap();
    assert_eq!(after, next);
}

#[test]
fn an_id_cut_across_two_steps_is_found() {
    use crate::testing::{el, master, uint};
    let info = master(ids::INFO, &[]);
    let tracks = master(ids::TRACKS, &[]);
    let cluster = |time, pad: usize| {
        master(
            ids::CLUSTER,
            &[
                uint(ids::CLUSTER_TIMESTAMP, time),
                el(ids::VOID, &vec![0; pad]),
            ],
        )
    };
    for pad in STEP - 60..STEP + 4 {
        let body = [info.clone(), tracks.clone(), cluster(1, pad), cluster(9, 3)];
        let head = master(ids::EBML, &[crate::testing::text(ids::DOC_TYPE, "webm")]);
        let file = [head, master(ids::SEGMENT, &body)].concat();
        let mkv = crate::read(&file, &limits()).unwrap();
        let first = mkv.first_cluster.unwrap();
        let size = file.len() as u64;
        let found = cluster_after(&file, &mkv, first + 1, size, &limits()).unwrap();
        assert_eq!(found.map(|c| c.time), Some(9), "{pad}");
    }
}
