//! Copies the files `tests/files/make.sh` made, from the start and from their second segment,
//! and checks where each frame goes against ffmpeg's copies of the same files with Melete's
//! command lines (MPEG-TS for H.264, fMP4 for HEVC): every frame's segment, presentation time
//! and decode time matched there, apart from the HEVC Matroska file's copy from its second
//! segment, where ffmpeg moves the open group of pictures' leading frames; there, Pieria's copy
//! equals ffmpeg's copy from the start.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;

use pieria_core::{Limits, Source};
use pieria_probe::Details;
use pieria_remux::{File, Role, Segmenter, Tracks, clocks, each_packet, start_at};

/// Each frame's segment, track, presentation time and decode time, in the order placed.
type Placed = Vec<(usize, Role, i64, i64)>;

fn copy(name: &str, first: usize) -> (Placed, u32) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name);
    let source = std::fs::File::open(path).unwrap();
    let limits = Limits::default();
    let report = pieria_probe::probe(&source, &limits).unwrap();
    let Details::Video(video) = &report.streams[0].details else {
        panic!("the first stream is the video");
    };
    let tracks = Tracks {
        video: report.streams[0].id,
        audio: Some(report.streams[1].id),
        reorder_frames: video.reorder_frames.unwrap(),
        frame_rate: video.frame_rate.unwrap(),
        // Stored times, in milliseconds for Matroska, as the counts below give them.
        audio_samples: None,
    };
    let (mkv, movie);
    let file = if name.ends_with(".mkv") {
        mkv = pieria_mkv::read(&source, &limits).unwrap();
        File::Matroska(&mkv)
    } else {
        movie = pieria_mp4::read(&source, &limits).unwrap();
        File::Mp4(&movie)
    };
    let clocks = clocks(&file, &tracks).unwrap();
    let scale = i128::from(clocks.0.timescale);
    let starts: Vec<i64> = pieria_probe::keyframes(&source, &limits, Some(0))
        .unwrap()
        .keyframes
        .iter()
        .map(|k| i64::try_from(i128::from(k.pts_ns) * scale / 1_000_000_000).unwrap())
        .collect();
    let start = (first > 0)
        .then(|| start_at(&source, &file, tracks.video, starts[first], &limits).unwrap());
    let mut segmenter = Segmenter::new(starts, first, clocks);
    let mut out = Vec::new();
    each_packet(&source, &file, &tracks, start, &limits, |p| {
        out.extend(segmenter.push(p));
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    out.extend(segmenter.finish());
    let placed = out
        .into_iter()
        .map(|(s, p)| (s, p.role, p.pts, p.dts))
        .collect();
    (placed, clocks.0.timescale)
}

fn count(placed: &Placed, segment: usize, role: Role) -> usize {
    placed
        .iter()
        .filter(|(s, r, ..)| *s == segment && *r == role)
        .count()
}

/// The decode time of segment `segment`'s first video frame, and the presentation time of its
/// first audio frame.
fn firsts(placed: &Placed, segment: usize) -> (i64, i64) {
    let first = |role| {
        placed
            .iter()
            .find(|(s, r, ..)| *s == segment && *r == role)
            .unwrap()
    };
    (first(Role::Video).3, first(Role::Audio).2)
}

fn check(name: &str, counts: [usize; 4], second: (i64, i64)) {
    let (placed, _) = copy(name, 0);
    assert_eq!(
        [
            count(&placed, 0, Role::Video),
            count(&placed, 0, Role::Audio),
            count(&placed, 1, Role::Video),
            count(&placed, 1, Role::Audio),
        ],
        counts,
        "{name}: frames in each segment"
    );
    assert_eq!(
        firsts(&placed, 1),
        second,
        "{name}: the second segment's start"
    );
    // Video comes in decode order, its decode times rising.
    let video: Vec<i64> = placed
        .iter()
        .filter(|(_, r, ..)| *r == Role::Video)
        .map(|p| p.3)
        .collect();
    assert!(
        video.windows(2).all(|w| w[0] < w[1]),
        "{name}: decode order"
    );
    // A copy from the second segment gives that segment exactly as the copy from the start.
    let (restart, _) = copy(name, 1);
    let mut from_start: Placed = placed.into_iter().filter(|p| p.0 == 1).collect();
    let mut restart = restart;
    from_start.sort_by_key(|p| (p.2, p.3, p.1 == Role::Audio));
    restart.sort_by_key(|p| (p.2, p.3, p.1 == Role::Audio));
    assert_eq!(restart, from_start, "{name}: the restart");
}

#[test]
fn h264_with_b_frames_from_matroska_works_its_decode_times_out() {
    // Milliseconds: the keyframe at 2 s is decoded 2 frames of 1/12 s earlier; the first
    // audio of the second segment is AAC's frame at 1.835 s, after the encoder delay.
    check("h264-bframes.mkv", [24, 87, 24, 102], (1833, 1835));
}

#[test]
fn h264_with_b_frames_from_mp4_uses_its_stored_decode_times() {
    // Ticks of 1/16000 s for the video and 1/48000 s for the audio.
    check("h264-bframes.mp4", [24, 87, 24, 102], (29_328, 88_072));
}

#[test]
fn restart_at_a_sync_sample_in_a_movie_fragment() {
    let name = "h264-tracks-apart.mp4";
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name);
    let source = std::fs::File::open(path).unwrap();
    let limits = Limits::default();
    let movie = pieria_mp4::read(&source, &limits).unwrap();
    let video = &movie.tracks[0];
    assert!(movie.fragmented);
    assert!(
        pieria_mp4::keyframes(&video.sample_tables, &limits)
            .unwrap()
            .is_empty()
    );
    let file = File::Mp4(&movie);
    let frames = pieria_mp4::fragments(&source, &movie, &limits)
        .only(&[video.id])
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    let shift = pieria_remux::edit_shift(&movie, video).unwrap();
    let offset = |sample: &pieria_mp4::FragmentSample| {
        start_at(
            &source,
            &file,
            u64::from(video.id),
            sample.sample.presentation_time + shift,
            &limits,
        )
    };
    let second = frames.iter().filter(|s| s.sample.sync).nth(1).unwrap();
    assert_eq!(offset(second).unwrap().at, second.sample.offset);
    assert!(offset(frames.iter().find(|s| !s.sample.sync).unwrap()).is_err());

    // A host might only have the fragment headers, with the earlier video
    // evicted and later fragments unavailable. Seeking needs neither.
    struct Headers<'a> {
        source: &'a std::fs::File,
        samples: &'a [pieria_mp4::FragmentSample],
        end: u64,
    }

    impl Source for Headers<'_> {
        fn size(&self) -> Option<u64> {
            self.source.size()
        }

        fn read_at(&self, at: u64, buf: &mut [u8]) -> std::io::Result<usize> {
            let end = at + buf.len() as u64;
            assert!(end <= self.end);
            for frame in self.samples {
                let sample = frame.sample;
                assert!(end <= sample.offset || at >= sample.offset + u64::from(sample.size));
            }
            self.source.read_at(at, buf)
        }
    }
    let headers = Headers {
        source: &source,
        samples: &frames,
        end: second.sample.offset,
    };
    let time = second.sample.presentation_time + shift;
    let seek = |limits| start_at(&headers, &file, u64::from(video.id), time, limits);
    assert_eq!(seek(&limits).unwrap().at, second.sample.offset);
    let tight = Limits {
        max_elements: 1,
        ..limits
    };
    assert!(matches!(
        seek(&tight),
        Err(pieria_core::Error::TooLarge { .. })
    ));

    let (whole, _) = copy(name, 0);
    let (restarted, _) = copy(name, 1);
    assert!(!restarted.is_empty());
    assert_eq!(
        restarted,
        whole.into_iter().filter(|p| p.0 == 1).collect::<Placed>()
    );
}

#[test]
fn a_restart_keeps_the_audio_a_fragmented_file_stores_before_the_keyframe() {
    let (whole, _) = copy("h264-tracks-apart.mp4", 0);
    let (restarted, _) = copy("h264-audio-apart-first.mp4", 1);
    let expected: Placed = whole.into_iter().filter(|p| p.0 == 1).collect();
    assert_eq!(restarted, expected);
}

#[test]
fn hevc_with_open_groups_of_pictures_from_matroska() {
    check("hevc-open-gop.mkv", [21, 50, 27, 75], (1583, 1595));
}

#[test]
fn hevc_with_open_groups_of_pictures_from_mp4() {
    check("hevc-open-gop.mp4", [21, 50, 27, 75], (25_328, 76_560));
}

#[test]
fn a_restart_keeps_the_audio_an_mp4_file_stores_before_the_keyframe() {
    let (whole, _) = copy("hevc-aac.mp4", 0);
    for first in 0..3 {
        let (placed, _) = copy("hevc-audio-first.mp4", first);
        let expected: Placed = whole.iter().filter(|p| p.0 >= first).copied().collect();
        assert_eq!(placed, expected, "from segment {first}");
    }
}

#[test]
fn places_laced_audio_through_its_blocks_duration_beside_video() {
    // E-AC-3 at 44.1 kHz laced four frames to a block of 139 ms (4 × 34.83 ms, rounded down),
    // the last four in a BlockGroup lasting 120 ms: ffprobe lists the frames at floor(k·B/4)
    // into their block, not a DefaultDuration (34 ms) apart, in milliseconds after the codec
    // delay.
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/video-laced.mkv");
    let source = std::fs::File::open(path).unwrap();
    let limits = Limits::default();
    let mkv = pieria_mkv::read(&source, &limits).unwrap();
    let tracks = Tracks {
        video: 1,
        audio: Some(2),
        reorder_frames: 2,
        frame_rate: (24, 1),
        audio_samples: None,
    };
    let mut audio = Vec::new();
    each_packet(
        &source,
        &File::Matroska(&mkv),
        &tracks,
        None,
        &limits,
        |p| {
            if p.role == Role::Audio {
                audio.push((p.pts, p.duration));
            }
            Ok(ControlFlow::Continue(()))
        },
    )
    .unwrap();
    let first: Vec<i64> = audio.iter().take(8).map(|a| a.0).collect();
    assert_eq!(first, [-6, 28, 63, 98, 134, 168, 203, 238]);
    assert_eq!(
        audio[..4].iter().map(|a| a.1).collect::<Vec<_>>(),
        [Some(34), Some(35), Some(35), Some(35)]
    );
    let last: Vec<(i64, Option<u64>)> = audio[audio.len() - 5..].to_vec();
    assert_eq!(
        last,
        [
            (2328, Some(30)),
            (2358, Some(30)),
            (2388, Some(30)),
            (2418, Some(30)),
            (2467, Some(33))
        ]
    );
}

#[test]
fn a_start_that_isnt_an_indexed_keyframe_is_refused() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/h264-bframes.mkv");
    let source = std::fs::File::open(path).unwrap();
    let limits = Limits::default();
    let mkv = pieria_mkv::read(&source, &limits).unwrap();
    assert!(start_at(&source, &File::Matroska(&mkv), 1, 1000, &limits).is_err());
    assert!(start_at(&source, &File::Matroska(&mkv), 1, 2000, &limits).is_ok());
}
