//! Lists the keyframes of the test files other crates' `make.sh` made, and checks them against
//! ffprobe's keyframe packets for the same files, noted beside each check.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use pieria_core::Limits;
use pieria_probe::{Keyframe, KeyframeList, keyframes};

fn list(crate_name: &str, name: &str) -> KeyframeList {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(crate_name)
        .join("tests/files")
        .join(name);
    let file = std::fs::File::open(path).unwrap();
    keyframes(&file, &Limits::default(), None).unwrap()
}

fn at(pts_ns: i64, dts_ns: Option<i64>) -> Keyframe {
    Keyframe { pts_ns, dts_ns }
}

#[test]
fn matroska_from_its_cues() {
    // ffprobe: one keyframe, pts 0, no decode times; start_time 0, 24/1, has_b_frames 0
    let k = list("pieria-mkv", "h264-aac-srt.mkv");
    assert_eq!(k.keyframes, [at(0, None)]);
    assert_eq!(
        (k.stream, k.start_ns, k.frame_rate, k.reorder_frames),
        (0, Some(0), Some((24, 1)), Some(0))
    );
}

#[test]
fn mp4_from_its_tables_and_fragments() {
    // ffprobe: keyframes at pts 0.083333 and 1.083333, dts 0 and 1, the second in a fragment;
    // has_b_frames 2
    let k = list("pieria-mp4", "h264-aac-fragmented.mp4");
    assert_eq!(
        k.keyframes,
        [
            at(83_333_333, Some(0)),
            at(1_083_333_333, Some(1_000_000_000))
        ]
    );
    assert_eq!(k.reorder_frames, Some(2));
}

#[test]
fn transport_streams_from_random_access_points_and_pictures() {
    // ffprobe: HEVC keyframes at pts 1.483333 and 2.483333, dts 1.4 and 2.275; start_time
    // 1.478
    let k = list("pieria-ts", "hevc-ac3.m2ts");
    assert_eq!(
        k.keyframes,
        [
            at(1_483_333_333, Some(1_400_000_000)),
            at(2_483_333_333, Some(2_275_000_000))
        ]
    );
    assert_eq!(k.start_ns, Some(1_478_000_000));
    // ffprobe: MPEG-2 I-pictures at pts 1.44 and 1.92, dts 1.4 and 1.88; has_b_frames 1
    let k = list("pieria-ts", "mpeg2-interlaced.ts");
    assert_eq!(
        k.keyframes,
        [
            at(1_440_000_000, Some(1_400_000_000)),
            at(1_920_000_000, Some(1_880_000_000))
        ]
    );
    assert_eq!(k.reorder_frames, Some(1));
}

#[test]
fn program_streams_from_their_pictures() {
    // ffprobe: I-pictures at pts 0.54, 1.02 and 1.5, the first with dts 0.5; the packets the
    // others start in give no times. start_time 0.534667, has_b_frames 1
    let k = list("pieria-ts", "ps-ac3.vob");
    assert_eq!(
        k.keyframes,
        [
            at(540_000_000, Some(500_000_000)),
            at(1_020_000_000, None),
            at(1_500_000_000, None)
        ]
    );
    assert_eq!(
        (k.start_ns, k.frame_rate, k.reorder_frames),
        (Some(534_666_666), Some((25, 1)), Some(1))
    );
    // ffprobe: I-pictures at pts -0.377689, 0.102311 and 0.582311, across the clock's wrap.
    let k = list("pieria-ts", "ps-wrap.vob");
    let times: Vec<_> = k.keyframes.iter().map(|k| k.pts_ns).collect();
    assert_eq!(times, [-377_688_888, 102_311_111, 582_311_111]);
    // MPEG-1. ffprobe: six I-pictures, the first at pts 0.54 and the others in packets without
    // times; one every 12 pictures of 25 a second, and the last picture.
    let k = list("pieria-ts", "mpeg1-video.mpg");
    let times: Vec<_> = k.keyframes.iter().map(|k| k.pts_ns / 1_000_000).collect();
    assert_eq!(times, [540, 1020, 1500, 1980, 2460, 2900]);
}

#[test]
fn refuses_a_stream_that_isnt_video() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../pieria-ts/tests/files/he-aac.ts");
    let file = std::fs::File::open(path).unwrap();
    assert!(keyframes(&file, &Limits::default(), None).is_err());
    assert!(keyframes(&file, &Limits::default(), Some(0)).is_err());
    assert!(keyframes(&file, &Limits::default(), Some(9)).is_err());
}
