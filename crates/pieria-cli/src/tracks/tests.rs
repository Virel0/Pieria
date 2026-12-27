use pieria_core::Limits;

use crate::testing::{Built, Subtitle, matroska, saved, write};

#[test]
fn times_text_blocks_without_a_duration_as_burning_in_does() {
    let s = 1_000_000_000_i64;
    let track = |default_duration_ns| Subtitle {
        codec_id: "S_TEXT/UTF8",
        private: Vec::new(),
        default_duration_ns,
        blocks: vec![
            (1_000, None, b"one".to_vec()),
            (3_000, Some(500), b"two".to_vec()),
            (4_000, None, b"last".to_vec()),
        ],
    };
    let durations = |default| {
        let path = saved("tracks.mkv", &matroska(None, &track(default), &[]));
        let file = std::fs::File::open(&*path).unwrap();
        let (subtitles, _) = super::read(&file, None, &Limits::default()).unwrap();
        subtitles
            .events
            .iter()
            .map(|e| e.duration_ns)
            .collect::<Vec<_>>()
    };
    // The last runs to the segment's end, at 5 s as the writer sets it.
    assert_eq!(durations(None), [2 * s, s / 2, s]);
    assert_eq!(
        durations(Some(700_000_000)),
        [7 * s / 10, s / 2, 7 * s / 10]
    );
}

#[test]
fn shows_a_last_block_whose_segment_seems_to_end_before_it() {
    // A Duration of 1 s counted from a first timestamp of 4 s: the block still shows.
    let built = Built {
        duration_ns: Some(1_000_000_000),
        subtitles: vec![Subtitle {
            codec_id: "S_TEXT/UTF8",
            private: Vec::new(),
            default_duration_ns: None,
            blocks: vec![(4_000, None, b"last".to_vec())],
        }],
        ..Built::default()
    };
    let path = saved("tracks-early-end.mkv", &write(&built));
    let file = std::fs::File::open(&*path).unwrap();
    let (subtitles, _) = super::read(&file, None, &Limits::default()).unwrap();
    assert_eq!(subtitles.events[0].duration_ns, i64::MAX - 4_000_000_000);
}

#[test]
fn a_limited_read_charges_every_sample_and_its_table_entry() {
    let track = Subtitle {
        codec_id: "S_TEXT/UTF8",
        private: Vec::new(),
        default_duration_ns: None,
        blocks: vec![
            (0, Some(500), vec![b'a'; 256]),
            (500, Some(500), vec![b'b'; 256]),
        ],
    };
    let path = saved("tracks-limited.mkv", &matroska(None, &track, &[]));
    let file = std::fs::File::open(&*path).unwrap();
    let read = |budget| {
        super::read_limited(
            &file,
            None,
            &Limits::default(),
            budget,
            super::Timeline::Media,
        )
    };
    assert!(read(512).is_err());
    assert_eq!(read(1024).unwrap().0.events.len(), 2);
}
