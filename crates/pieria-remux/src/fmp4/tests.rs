use pieria_core::Limits;
use pieria_probe::Details;

use super::*;

/// A chunk of H.264 with AAC at 44.1 kHz from Matroska, its one audio frame lasting
/// `audio_duration` milliseconds, written as a fragment.
fn fragment_with(audio_duration: u64) -> Result<usize, Error> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/h264-aac.mkv");
    let source = std::fs::File::open(path).unwrap();
    let limits = Limits::default();
    let report = pieria_probe::probe(&source, &limits).unwrap();
    let Details::Video(v) = &report.streams[0].details else {
        panic!("the first stream is the video");
    };
    let mkv = pieria_mkv::read(&source, &limits).unwrap();
    let file = File::Matroska(&mkv);
    let tracks = Tracks {
        video: report.streams[0].id,
        audio: Some(report.streams[1].id),
        reorder_frames: v.reorder_frames.unwrap(),
        frame_rate: v.frame_rate.unwrap(),
        audio_samples: None,
    };
    let streams = Streams {
        video: &report.streams[0],
        audio: Some(&report.streams[1]),
        dolby_vision: false,
        dolby_vision_to_81: false,
    };
    let mut fmp4 = Fmp4::new(&source, &file, &tracks, &streams, 0, &limits).unwrap();
    let frame = |duration: u64, keyframe: bool| Frame {
        pts: 0,
        dts: 0,
        duration,
        keyframe,
        data: vec![0; 8],
    };
    let chunk = Chunk {
        segment: 0,
        video: vec![frame(42, true)],
        audio: vec![frame(audio_duration, true)],
    };
    fmp4.fragment(&chunk).map(<[u8]>::len)
}

#[test]
fn a_last_frame_lasting_longer_than_a_fragment_holds_is_cut_short_not_refused() {
    assert!(fragment_with(23).is_ok());
    // 10^9 ms, about 11.6 days, is more 1/44,100 s ticks than 32 bits hold.
    assert!(fragment_with(1_000_000_000).is_ok());
}

#[test]
fn a_fragment_starts_where_the_last_one_ended() {
    // Two chunks of one video frame each, 42 ms apart, the first lasting 41: the second fragment
    // starts at 41 ms, and its frame keeps its composition offset.
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/h264-aac.mkv");
    let source = std::fs::File::open(path).unwrap();
    let limits = Limits::default();
    let report = pieria_probe::probe(&source, &limits).unwrap();
    let mkv = pieria_mkv::read(&source, &limits).unwrap();
    let tracks = Tracks {
        video: report.streams[0].id,
        audio: None,
        reorder_frames: 0,
        frame_rate: (24, 1),
        audio_samples: None,
    };
    let streams = Streams {
        video: &report.streams[0],
        audio: None,
        dolby_vision: false,
        dolby_vision_to_81: false,
    };
    let mut fmp4 = Fmp4::new(
        &source,
        &File::Matroska(&mkv),
        &tracks,
        &streams,
        0,
        &limits,
    )
    .unwrap();
    let chunk = |dts: i64, duration: u64| Chunk {
        segment: 0,
        video: vec![Frame {
            pts: dts + 84,
            dts,
            duration,
            keyframe: true,
            data: vec![0; 8],
        }],
        audio: Vec::new(),
    };
    let (a, b) = (chunk(0, 41), chunk(42, 41));
    let first = fmp4.samples(0, &a.video).unwrap();
    assert_eq!((first.0, first.1[0].duration), (0, 41 * 90));
    let second = fmp4.samples(0, &b.video).unwrap();
    assert_eq!(second.0, 41 * 90);
    assert_eq!(second.1[0].composition_offset, 84 * 90);
}

#[test]
fn host_avc_mp4_checks_the_track_again_even_for_direct_requests() {
    let source = include_bytes!("../../tests/files/h264-bframes.mp4").as_slice();
    let limits = Limits::default();
    let report = pieria_probe::probe(source, &limits).unwrap();
    let movie = pieria_mp4::read(source, &limits).unwrap();
    let tracks = Tracks {
        video: report.streams[0].id,
        audio: None,
        reorder_frames: 2,
        frame_rate: (12, 1),
        audio_samples: None,
    };
    let streams = Streams {
        video: &report.streams[0],
        audio: None,
        dolby_vision: false,
        dolby_vision_to_81: false,
    };
    let new = |m: &pieria_mp4::Movie| {
        AvcFragment::new(source, &File::Mp4(m), &tracks, &streams, &limits, None)
    };
    let map = new(&movie).unwrap().init().unwrap();
    let init = pieria_mp4::read(map.as_slice(), &limits).unwrap();
    assert_eq!(init.tracks[0].timescale, movie.tracks[0].timescale);
    assert_eq!(
        init.tracks[0].entries[0].atom(b"avcC"),
        movie.tracks[0].entries[0].atom(b"avcC")
    );
    assert_eq!(init.tracks[1].entries[0].format.bytes(), *b"mp4a");
    let mut changed = movie.clone();
    changed.tracks[0].sample_tables.chunks[0].description = 2;
    assert!(new(&changed).is_err());
    changed = movie.clone();
    changed.tracks[0].edits[0].rate = 0;
    assert!(new(&changed).is_err());
    changed = movie.clone();
    changed.tracks[0]
        .entries
        .push(movie.tracks[0].entries[0].clone());
    assert!(new(&changed).is_err());
    changed = movie.clone();
    changed.tracks[0].entries[0].format.0 = *b"avc3";
    assert!(new(&changed).is_err());
    changed = movie.clone();
    changed.tracks[0].edits[0].duration /= 2;
    assert!(new(&changed).is_err());
    changed = movie.clone();
    changed.major_brand = None;
    assert!(new(&changed).is_err());
    changed = movie.clone();
    changed.fragmented = true;
    assert!(new(&changed).is_err());
}
