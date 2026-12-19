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

    type Said = Result<Option<bool>, Failure>;
    let limits = Limits::default();
    let never = || -> Said { panic!("asked of a decoder timed by frame") };
    // Neither decoder opens NVDEC before its first picture.
    let mut vc1 = Decoder::NvVc1(Box::new(Vc1Decoder::new(0, &limits)));
    let mut av1 = Decoder::Nvdec(Box::new(Av1Decoder::new(0, &limits)));
    let timed = |decoder: &mut Decoder<'_>, said: &dyn Fn() -> Said, stored: [i64; 4]| {
        let (mut presented, undecided) = times(decoder, (1, 1_000), said).ok().unwrap();
        for time in stored {
            presented.read(time);
        }
        (presented.pts(0), presented.pts(1), undecided)
    };
    // Frames decoded I P B B, their timestamps presentation times: by place they're sorted,
    // by frame each frame's own.
    let stored = [0, 120, 40, 80];
    let sorted = timed(&mut vc1, &|| Ok(Some(false)), stored);
    assert_eq!(sorted, (Some(0), Some(40), false));
    assert_eq!(timed(&mut av1, &never, stored), (Some(0), Some(120), false));
    // Decoding times a frame ahead: a place's time is the next frame's.
    let ahead = timed(&mut vc1, &|| Ok(Some(true)), [0, 40, 80, 120]);
    assert_eq!(ahead, (Some(40), Some(80), false));
    // Timestamps that haven't said: the pictures' own times for now, and to be watched.
    let unsaid = timed(&mut vc1, &|| Ok(None), [0, 40, 80, 120]);
    assert_eq!(unsaid, (Some(0), Some(40), true));
    // A file that can't be read for it stops the run.
    let failed = times(&mut vc1, (1, 1_000), &|| Err(Failure::new(5, "unread")));
    assert_eq!(failed.err().map(|f| f.code), Some(5));
}

/// What the transcode reads of the VP9 test file `name`: its probe report and container.
fn opened(name: &str) -> (std::fs::File, pieria_probe::Report, super::super::Read) {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name)
        .into_os_string();
    let limits = Limits::default();
    let source = crate::open(&path).unwrap();
    let report = pieria_probe::probe(&source, &limits).unwrap();
    let read = if name.ends_with(".mp4") {
        super::super::Read::Mp4(pieria_mp4::read(&source, &limits).unwrap())
    } else {
        super::super::Read::Matroska(pieria_mkv::read(&source, &limits).unwrap())
    };
    (source, report, read)
}

fn tracks(id: u64) -> Tracks {
    Tracks {
        video: id,
        audio: None,
        reorder_frames: 0,
        frame_rate: (24, 1),
        audio_samples: None,
    }
}

#[test]
fn vp9_output_keeps_the_colour_tags_its_container_gives() {
    // The tags each VP9 test file's output had before the probe read VP9's frames: from the
    // container's own colour description alone.
    let wanted = Wanted::default();
    for (name, tags) in [
        ("vp9-altref-256x144.webm", None),
        ("vp9-altref-256x144.mp4", None),
        ("vp9-bt709-full-256x144.webm", Some(([1, 1, 1], true))),
        ("vp9-pq-256x144.webm", Some(([9, 16, 9], false))),
        ("vp9-pq-mastering-256x144.webm", Some(([9, 16, 9], false))),
        ("vp9-four-four-four.webm", None),
        ("vp9-twelve-bit.webm", None),
    ] {
        let (source, report, read) = opened(name);
        let file = read.file();
        let stream = &report.streams[0];
        let pieria_probe::Details::Video(details) = &stream.details else {
            panic!("{name}: not video");
        };
        let input = Input {
            source: &source,
            file: &file,
            stream,
            codec: Codec::Vp9,
            tracks: tracks(stream.id),
            start: None,
        };
        let tagged = super::super::setup::tagged(&input, details);
        assert_eq!(
            super::super::setup::colour(tagged.as_ref(), &wanted),
            tags,
            "{name}"
        );
    }
    // The MP4 copy has no `colr`: the probe gives the frame's range, which isn't a tag.
    let (source, report, read) = opened("vp9-altref-256x144.mp4");
    let file = read.file();
    let stream = &report.streams[0];
    let pieria_probe::Details::Video(details) = &stream.details else {
        panic!("not video");
    };
    assert!(details.colour.is_some());
    let input = Input {
        source: &source,
        file: &file,
        stream,
        codec: Codec::Vp9,
        tracks: tracks(stream.id),
        start: None,
    };
    assert_eq!(super::super::setup::tagged(&input, details), None);
}

#[test]
fn vp9s_depth_is_read_from_the_frames_from_the_start_whatever_the_probe_says() {
    let (source, report, read) = opened("vp9-altref-256x144.webm");
    let file = read.file();
    let stream = &report.streams[0];
    let pieria_probe::Details::Video(details) = &stream.details else {
        panic!("not video");
    };
    let mut said = details.clone();
    said.bit_depth = Some(12);
    let depth = super::super::setup::source_depth(
        (&source, &file),
        (&tracks(stream.id), None),
        (Codec::Vp9, &said),
    );
    assert_eq!(depth.unwrap(), Some(8));
}
