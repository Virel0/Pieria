use super::*;

const S: i64 = 1_000_000_000;

#[test]
fn pictures_fall_in_the_segment_whose_start_they_reach() {
    let mut cuts = Cuts::new(vec![0, 6 * S, 12 * S], 0);
    assert_eq!(cuts.place(0), Some(0));
    assert_eq!(cuts.place(6 * S - 1), Some(0));
    assert_eq!(cuts.place(6 * S), Some(1));
    // Past a start with no picture before it: the later segment, the one between left empty.
    assert_eq!(cuts.place(13 * S), Some(2));
    // Past the last start, the last segment runs on.
    assert_eq!(cuts.place(100 * S), Some(2));
}

#[test]
fn pictures_before_the_first_segment_are_left_out_but_later_ones_never_go_back() {
    let mut cuts = Cuts::new(vec![0, 6 * S, 12 * S], 1);
    assert_eq!(cuts.place(5 * S), None);
    assert_eq!(cuts.place(6 * S + 1), Some(1));
    // A time before the last one's stays in its segment.
    assert_eq!(cuts.place(6 * S - 1), Some(1));
    assert_eq!(cuts.place(12 * S), Some(2));
    assert_eq!(cuts.place(11 * S), Some(2));
}

#[test]
fn ticks_become_nanoseconds_rounded_to_the_nearest() {
    assert_eq!(nanoseconds(1001, (1, 24_000)), 41_708_333);
    assert_eq!(nanoseconds(2002, (1, 24_000)), 83_416_667);
    assert_eq!(nanoseconds(42, (1_000_000, 1_000_000_000)), 42_000_000);
    assert_eq!(nanoseconds(-1001, (1, 24_000)), -41_708_333);
}

#[test]
fn whole_files_start_a_segment_every_interval_of_pictures() {
    let mut cuts = Cuts::every(6 * S);
    // A still picture shown for 7 s, then pictures every second: no segment is left empty.
    let placed: Vec<usize> = [0, 7, 8, 12, 13, 14, 30]
        .iter()
        .map(|&s| cuts.place(s * S).unwrap())
        .collect();
    assert_eq!(placed, [0, 1, 1, 1, 2, 2, 3]);
    // Pictures before zero, as B-frames can be, start the first segment too.
    let mut cuts = Cuts::every(6 * S);
    assert_eq!(cuts.place(-S / 10), Some(0));
    assert_eq!(cuts.place(5 * S), Some(0));
    assert_eq!(cuts.place(6 * S), Some(1));
}

#[test]
fn the_decoder_hears_the_containers_colour() {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files/vp9-pq-256x144.webm")
        .into_os_string();
    let limits = Limits::default();
    let source = crate::open(&path).unwrap();
    let report = pieria_probe::probe(&source, &limits).unwrap();
    let mkv = pieria_mkv::read(&source, &limits).unwrap();
    let file = File::Matroska(&mkv);
    let stream = &report.streams[0];
    let input = Input {
        source: &source,
        file: &file,
        stream,
        codec: Codec::Vp9,
        tracks: Tracks {
            video: stream.id,
            audio: None,
            reorder_frames: 0,
            frame_rate: (24, 1),
            audio_samples: None,
        },
        start: None,
    };
    let colour = input.colour().unwrap();
    assert_eq!(
        (colour.primaries, colour.transfer, colour.matrix),
        (9, 16, 9)
    );
}

#[test]
fn vc1_through_nvdec_is_timed_by_place_and_the_rest_by_frame() {
    use pieria_nvenc::nvdec::{Av1Decoder, Vc1Decoder};

    let limits = Limits::default();
    let never = || -> Result<bool, Failure> { panic!("asked of a decoder timed by frame") };
    // Neither decoder opens NVDEC before its first picture.
    let mut vc1 = Decoder::NvVc1(Box::new(Vc1Decoder::new(0, &limits)));
    let mut av1 = Decoder::Nvdec(Box::new(Av1Decoder::new(0, &limits)));
    // Frames decoded I P B B, their timestamps presentation times: by place they're sorted,
    // by frame each frame's own.
    let mut sorted = times(&mut vc1, (1, 1_000), &|| Ok(false)).ok().unwrap();
    let mut own = times(&mut av1, (1, 1_000), &never).ok().unwrap();
    for time in [0, 120, 40, 80] {
        sorted.read(time);
        own.read(time);
    }
    assert_eq!((sorted.pts(1), own.pts(1)), (Some(40), Some(120)));
    // Decoding times a frame ahead: a place's time is the next frame's.
    let mut ahead = times(&mut vc1, (1, 1_000), &|| Ok(true)).ok().unwrap();
    for time in [0, 40, 80, 120] {
        ahead.read(time);
    }
    assert_eq!((ahead.pts(0), ahead.pts(1)), (Some(40), Some(80)));
    // A file that can't be read for it stops the run.
    let failed = times(&mut vc1, (1, 1_000), &|| Err(Failure::new(5, "unread")));
    assert_eq!(failed.err().map(|f| f.code), Some(5));
}
