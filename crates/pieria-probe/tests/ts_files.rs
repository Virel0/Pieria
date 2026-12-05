//! Describes the transport stream test files `pieria-ts`'s `tests/files/make.sh` made with
//! ffmpeg, and checks each field against what ffprobe reports for the same file, noted beside
//! each check.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

mod common;

use common::{audio, report, video};
use pieria_probe::{Codec, Container};

#[test]
fn h264_and_aac() {
    // ffprobe: mpegts, duration 2.021333, bit_rate 113841
    let r = report("pieria-ts", "h264-aac.ts");
    assert_eq!(r.container, Container::MpegTs);
    assert_eq!(r.duration_ns, Some(2_021_333_333));
    assert_eq!(r.bit_rate, Some(113_841));
    // ffprobe: id 0x100, h264, Constrained Baseline, level 10, 64x48, 24/1
    assert_eq!(
        (r.streams[0].id, &r.streams[0].codec),
        (0x100, &Codec::H264)
    );
    let v = video(&r, 0);
    assert_eq!(
        (v.width, v.height, v.frame_rate, v.profile_name, v.level),
        (
            64,
            48,
            Some((24, 1)),
            Some("Constrained Baseline"),
            Some(10)
        )
    );
    // ffprobe: id 0x101, aac, LC, 48000, stereo, language fra. ADTS describes only the core,
    // so the profile and rate are left unknown.
    assert_eq!((r.streams[1].id, &r.streams[1].codec), (0x101, &Codec::Aac));
    assert_eq!(r.streams[1].language.as_deref(), Some("fra"));
    let a = audio(&r, 1);
    assert_eq!(
        (a.channels, a.sample_rate, a.profile),
        (Some(2), None, None)
    );
    // ffprobe: no stream is default.
    assert!(r.streams.iter().all(|s| !s.default));
}

#[test]
fn blu_ray_style_hevc_and_ac3() {
    // ffprobe: duration 2.005333, bit_rate 196085; id 0x1011, hevc, Main, 24/1; id 0x1100,
    // ac3, 48000, mono
    let r = report("pieria-ts", "hevc-ac3.m2ts");
    assert_eq!(r.duration_ns, Some(2_005_333_333));
    assert_eq!(r.bit_rate, Some(196_085));
    assert_eq!(
        (r.streams[0].id, &r.streams[0].codec),
        (0x1011, &Codec::Hevc)
    );
    let v = video(&r, 0);
    assert_eq!(
        (v.profile_name, v.frame_rate),
        (Some("Main"), Some((24, 1)))
    );
    assert_eq!(
        (r.streams[1].id, &r.streams[1].codec),
        (0x1100, &Codec::Ac3)
    );
    let a = audio(&r, 1);
    assert_eq!((a.sample_rate, a.channels), (Some(48_000), Some(1)));
}
