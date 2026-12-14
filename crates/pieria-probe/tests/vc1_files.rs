//! Describes the VC-1 test files this crate's `tests/files/make.sh` made (headers written by
//! hand, copied by ffmpeg into Matroska and transport streams), lists their keyframes, and checks
//! each field against what ffprobe reports for the same file, noted beside each check.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

#[allow(dead_code, reason = "VC-1 files have no audio for common::audio")]
mod common;

use common::{report, video};
use pieria_core::Limits;
use pieria_probe::{Chroma, Codec, Colour, Container, Keyframe, keyframes};

fn keyframe_times(name: &str) -> Vec<i64> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name);
    let file = std::fs::File::open(path).unwrap();
    let list = keyframes(&file, &Limits::default(), None).unwrap();
    list.keyframes.iter().map(|k: &Keyframe| k.pts_ns).collect()
}

/// What ffprobe reports alike for every copy of the Advanced profile stream: vc1, Advanced,
/// level 1, 176x144, 12:11, yuv420p, progressive, BT.709 primaries and transfer, and the
/// smpte170m matrix.
fn check_advanced(name: &str) -> pieria_probe::Report {
    let r = report("pieria-probe", name);
    assert_eq!(r.streams.len(), 1);
    assert_eq!(r.streams[0].codec, Codec::Vc1);
    let v = video(&r, 0);
    assert_eq!((v.width, v.height), (176, 144));
    assert_eq!(v.sample_aspect_ratio, Some((12, 11)));
    assert_eq!(
        (v.profile, v.profile_name, v.level),
        (Some(3), Some("Advanced"), Some(1))
    );
    assert_eq!(
        (v.bit_depth, v.chroma, v.interlaced),
        (Some(8), Some(Chroma::Yuv420), Some(false))
    );
    let colour = Colour {
        primaries: 1,
        transfer: 1,
        matrix: 6,
        full_range: Some(false),
    };
    assert_eq!(v.colour, Some(colour));
    r
}

#[test]
fn advanced_profile_in_a_transport_stream() {
    // ffprobe: mpegts, id 0x100, codec tag VC-1, start_time 1.400000, duration 0.180000,
    // r_frame_rate 50/1 (ffmpeg's copy spaced the frames 20 ms apart; the header says 25).
    let r = check_advanced("vc1-advanced.ts");
    assert_eq!(r.container, Container::MpegTs);
    assert_eq!(r.streams[0].id, 0x100);
    assert_eq!(
        (r.start_ns, r.duration_ns),
        (Some(1_400_000_000), Some(180_000_000))
    );
    assert_eq!(video(&r, 0).frame_rate, Some((50, 1)));
    // ffprobe: keyframe packets at 1.400000 and 1.500000, the two entry points.
    assert_eq!(
        keyframe_times("vc1-advanced.ts"),
        [1_400_000_000, 1_500_000_000]
    );
}

#[test]
fn advanced_profile_in_a_blu_ray_style_stream() {
    // ffprobe: id 0x1011, start_time 1.400000, duration 0.180000; keyframes as above.
    let r = check_advanced("vc1-advanced.m2ts");
    assert_eq!(r.streams[0].id, 0x1011);
    assert_eq!(r.duration_ns, Some(180_000_000));
    assert_eq!(
        keyframe_times("vc1-advanced.m2ts"),
        [1_400_000_000, 1_500_000_000]
    );
}

#[test]
fn advanced_profile_in_matroska() {
    // ffprobe: matroska, codec tag WVC1, r_frame_rate 25/1, duration 0.200000.
    let r = check_advanced("vc1-advanced.mkv");
    assert_eq!(r.container, Container::Matroska);
    assert_eq!(r.duration_ns, Some(200_000_000));
    assert_eq!(video(&r, 0).frame_rate, Some((25, 1)));
}

#[test]
fn main_profile_in_matroska() {
    // ffprobe: wmv3 (ffmpeg's name for VC-1's Simple and Main profiles), Main, codec tag WMV3,
    // 176x144, yuv420p, r_frame_rate 25/1, has_b_frames 0, no level (-99), no aspect ratio.
    let r = report("pieria-probe", "vc1-main.mkv");
    assert_eq!(r.streams[0].codec, Codec::Vc1);
    let v = video(&r, 0);
    assert_eq!((v.width, v.height, v.frame_rate), (176, 144, Some((25, 1))));
    assert_eq!(
        (v.profile, v.profile_name, v.level),
        (Some(1), Some("Main"), None)
    );
    assert_eq!((v.sample_aspect_ratio, v.reorder_frames), (None, Some(0)));
    assert_eq!(
        (v.bit_depth, v.chroma, v.interlaced),
        (Some(8), Some(Chroma::Yuv420), Some(false))
    );
    // ffprobe: keyframe packets at 0 and 0.200000, as annex L's KEY flags marked them.
    assert_eq!(keyframe_times("vc1-main.mkv"), [0, 200_000_000]);
}

#[test]
fn coded_size_and_colour_where_the_display_size_differs() {
    // ffprobe: vc1, Advanced, level 1, 176x144 (coded at 176x144, display extension 320x240),
    // 1:1, bt470bg primaries, smpte170m matrix; its transfer, a gamma of 2.2 (H.273's 4), it
    // gives as unknown.
    let r = report("pieria-probe", "vc1-display.ts");
    assert_eq!(r.streams[0].codec, Codec::Vc1);
    let v = video(&r, 0);
    assert_eq!((v.width, v.height), (176, 144));
    assert_eq!(v.sample_aspect_ratio, Some((1, 1)));
    let colour = Colour {
        primaries: 5,
        transfer: 4,
        matrix: 6,
        full_range: Some(false),
    };
    assert_eq!(v.colour, Some(colour));
}
