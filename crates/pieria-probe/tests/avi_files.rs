//! Describes the AVI test files `pieria-avi`'s `tests/files/make.sh` made with ffmpeg, and checks
//! each field against what ffprobe reports for the same file, noted beside each check.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

mod common;

use common::{audio, report, video};
use pieria_probe::{AudioProfile, Chroma, Codec, Container};

#[test]
fn h264_and_mp3() {
    // ffprobe: duration=0.600816, bit_rate=209368, start 0, no stream default
    let r = report("pieria-avi", "h264-mp3.avi");
    assert_eq!(r.container, Container::Avi);
    assert_eq!(
        (r.duration_ns, r.bit_rate),
        (Some(600_816_326), Some(209_368))
    );
    assert_eq!(r.start_ns, Some(0));
    assert!(r.streams.iter().all(|s| !s.default));
    // ffprobe: h264 High, level 10, 64x48, SAR 1:1, r_frame_rate 25/1, has_b_frames 2
    assert_eq!(r.streams[0].codec, Codec::H264);
    let v = video(&r, 0);
    assert_eq!(
        (v.width, v.height, v.sample_aspect_ratio),
        (64, 48, Some((1, 1)))
    );
    assert_eq!(
        (v.frame_rate, v.profile_name, v.level),
        (Some((25, 1)), Some("High"), Some(10))
    );
    assert_eq!(
        (v.chroma, v.reorder_frames, v.interlaced),
        (Some(Chroma::Yuv420), Some(2), Some(false))
    );
    // ffprobe: mp3, 44100 Hz, mono
    assert_eq!(r.streams[1].codec, Codec::Mp3);
    let a = audio(&r, 1);
    assert_eq!((a.sample_rate, a.channels), (Some(44_100), Some(1)));
}

#[test]
fn h264_at_ntsc_rate_and_aac() {
    // ffprobe: duration=0.597333, bit_rate=240348; r_frame_rate 30000/1001; aac LC, 48000, 2
    let r = report("pieria-avi", "h264-aac.avi");
    assert_eq!(
        (r.duration_ns, r.bit_rate),
        (Some(597_333_333), Some(240_348))
    );
    assert_eq!(video(&r, 0).frame_rate, Some((30_000, 1001)));
    assert_eq!(r.streams[1].codec, Codec::Aac);
    let a = audio(&r, 1);
    assert_eq!(
        (a.sample_rate, a.channels, a.profile),
        (Some(48_000), Some(2), Some(AudioProfile::AacLc))
    );
}

#[test]
fn mpeg4_part_2_and_ac3() {
    // ffprobe: duration=0.544000, bit_rate=314029; mpeg4 64x48 SAR 1:1 25/1; ac3 48000 mono
    let r = report("pieria-avi", "mpeg4-ac3.avi");
    assert_eq!(
        (r.duration_ns, r.bit_rate),
        (Some(544_000_000), Some(314_029))
    );
    assert_eq!(r.streams[0].codec, Codec::Mpeg4Part2);
    let v = video(&r, 0);
    assert_eq!(
        (v.width, v.height, v.sample_aspect_ratio),
        (64, 48, Some((1, 1)))
    );
    // MPEG-4 Part 2's headers aren't read: ffprobe's profile and has_b_frames aren't given.
    assert_eq!((v.profile_name, v.reorder_frames), (None, None));
    assert_eq!(r.streams[1].codec, Codec::Ac3);
    let a = audio(&r, 1);
    assert_eq!((a.sample_rate, a.channels), (Some(48_000), Some(1)));
}

#[test]
fn motion_jpeg_and_pcm() {
    // ffprobe: duration=0.120000, bit_rate=968400; mjpeg 32x24; pcm_s16le 8000 mono 16 bits
    let r = report("pieria-avi", "mjpeg-pcm.avi");
    assert_eq!(
        (r.duration_ns, r.bit_rate),
        (Some(120_000_000), Some(968_400))
    );
    assert_eq!(r.streams[0].codec, Codec::Other("MJPG".to_owned()));
    assert_eq!((video(&r, 0).width, video(&r, 0).height), (32, 24));
    assert_eq!(r.streams[1].codec, Codec::Pcm);
    let a = audio(&r, 1);
    assert_eq!(
        (a.sample_rate, a.channels, a.bit_depth),
        (Some(8000), Some(1), Some(16))
    );
    // ffprobe: pcm_s16le, 6 channels
    let r = report("pieria-avi", "mjpeg-pcm-5.1.avi");
    assert_eq!(
        (r.streams[1].codec.clone(), audio(&r, 1).channels),
        (Codec::Pcm, Some(6))
    );
}

#[test]
fn a_file_cut_short_lasts_as_long_as_the_data_it_holds() {
    // ffprobe estimates 0.496327 from the bit rate; the whole chunks left reach 6 frames at 25
    // fps (0.24 s) and 8 MP3 frames (0.209 s).
    let r = report("pieria-avi", "truncated.avi");
    assert_eq!(r.duration_ns, Some(240_000_000));
}
