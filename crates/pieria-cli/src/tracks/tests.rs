use pieria_core::Limits;

use crate::testing::{Subtitle, matroska, saved};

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
