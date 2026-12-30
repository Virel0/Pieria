use pieria_core::Limits;
use pieria_mp4::Edit;

use super::*;

/// The movie and AAC track of a test file, to change.
fn movie() -> Movie {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/audio-aac.mp4");
    let data = std::fs::read(path).unwrap();
    pieria_mp4::read(&data[..], &Limits::default()).unwrap()
}

fn edit(duration: u64, media_time: Option<u64>, rate: i32) -> Edit {
    Edit {
        duration,
        media_time,
        rate,
    }
}

fn times(movie: &Movie) -> Vec<TimeRun> {
    movie.tracks[0].sample_tables.times.clone()
}

#[test]
fn an_edit_of_media_starts_and_ends_the_track() {
    let mut m = movie();
    let scale = u64::from(m.timescale);
    // An empty second, then two seconds from 1024 ticks in.
    m.tracks[0].edits = vec![
        edit(scale, None, NORMAL_RATE),
        edit(2 * scale, Some(1024), NORMAL_RATE),
    ];
    let t = timing(&m, &m.tracks[0], &Codec::Aac, &times(&m)).unwrap();
    assert_eq!(
        (t.start, t.end, t.edited),
        (1024, Some(1024 + 96_000), true)
    );
    assert_eq!(t.shift, 48_000 - 1024);
}

#[test]
fn a_fragmented_movies_edit_of_length_0_has_no_end() {
    let mut m = movie();
    m.tracks[0].edits = vec![edit(0, Some(1024), NORMAL_RATE)];
    let ends = |m: &Movie| {
        let t = timing(m, &m.tracks[0], &Codec::Aac, &times(m)).unwrap();
        (t.shift, t.start, t.end, t.edited)
    };
    assert_eq!(ends(&m), (-1024, 1024, Some(1024), true));
    m.fragmented = true;
    assert_eq!(ends(&m), (-1024, 1024, None, false));
}

#[test]
fn edit_lists_that_cut_or_stretch_are_refused() {
    let mut m = movie();
    for edits in [
        vec![
            edit(100, Some(0), NORMAL_RATE),
            edit(100, Some(500), NORMAL_RATE),
        ],
        vec![edit(100, Some(0), NORMAL_RATE / 2)],
        vec![
            edit(100, Some(0), NORMAL_RATE),
            edit(100, None, NORMAL_RATE),
        ],
        vec![edit(100, None, NORMAL_RATE)],
    ] {
        m.tracks[0].edits = edits;
        let refused = timing(&m, &m.tracks[0], &Codec::Aac, &times(&m));
        assert!(matches!(refused, Err(Error::Unsupported { .. })));
    }
}

#[test]
fn without_an_edit_list_aac_follows_apples_note() {
    let mut m = movie();
    m.tracks[0].edits.clear();
    let total = length(&times(&m));
    let whole = u32::try_from(total).unwrap();
    let note = |priming, padding| Gapless {
        priming,
        padding,
        track: Some(m.tracks[0].id),
    };
    m.gapless = Some(note(2112, 1000));
    let t = timing(&m, &m.tracks[0], &Codec::Aac, &times(&m)).unwrap();
    assert_eq!(
        (t.shift, t.start, t.end, t.edited),
        (-2112, 2112, Some(total - 1000), false)
    );
    // Not for another codec, nor for a note of another track.
    assert_eq!(
        timing(&m, &m.tracks[0], &Codec::Ac3, &times(&m))
            .unwrap()
            .shift,
        0
    );
    m.gapless = Some(Gapless {
        track: Some(99),
        ..note(2112, 0)
    });
    assert_eq!(
        timing(&m, &m.tracks[0], &Codec::Aac, &times(&m))
            .unwrap()
            .shift,
        0
    );
    // Priming ffmpeg ignores, and padding of the whole track.
    m.gapless = Some(note(16_384, whole));
    let t = timing(&m, &m.tracks[0], &Codec::Aac, &times(&m)).unwrap();
    assert_eq!((t.shift, t.end), (0, Some(total)));
    // A note that would keep nothing is ignored.
    m.gapless = Some(note(2112, whole - 100));
    assert_eq!(
        timing(&m, &m.tracks[0], &Codec::Aac, &times(&m))
            .unwrap()
            .end,
        None
    );
}

#[test]
fn an_edit_starting_past_the_media_is_left_aside() {
    let mut m = movie();
    let total = length(&times(&m));
    m.tracks[0].edits = vec![edit(100, Some(total), NORMAL_RATE)];
    let t = timing(&m, &m.tracks[0], &Codec::Aac, &times(&m)).unwrap();
    assert_eq!((t.shift, t.start, t.end), (0, 0, None));
}

#[test]
fn an_edit_list_moving_times_past_a_timestamp_is_refused() {
    // An empty edit of 2^40 ticks of a movie counting one a second, for a track counting 2^24 a
    // second: 2^64 of the track's ticks.
    let mut m = movie();
    m.timescale = 1;
    m.tracks[0].timescale = 1 << 24;
    m.tracks[0].edits = vec![
        edit(1 << 40, None, NORMAL_RATE),
        edit(1, Some(0), NORMAL_RATE),
    ];
    let refused = timing(&m, &m.tracks[0], &Codec::Aac, &times(&m));
    assert!(matches!(refused, Err(Error::Invalid { .. })), "{refused:?}");
}
