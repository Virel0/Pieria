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
use pieria_probe::{AudioProfile, Codec, Container};

#[test]
fn h264_and_aac() {
    // ffprobe: mpegts, duration 2.021333, bit_rate 113841
    let r = report("pieria-ts", "h264-aac.ts");
    assert_eq!(r.container, Container::MpegTs);
    assert_eq!(r.duration_ns, Some(2_021_333_333));
    assert_eq!(r.bit_rate, Some(113_841));
    // ffprobe: start_time 1.400000, the audio's first presentation time
    assert_eq!(r.start_ns, Some(1_400_000_000));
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
    // ffprobe: id 0x101, aac, LC, 48000, stereo, language fra. ADTS describes only the core;
    // no frame ends with SBR data, so it's plain AAC at the core's rate.
    assert_eq!((r.streams[1].id, &r.streams[1].codec), (0x101, &Codec::Aac));
    assert_eq!(r.streams[1].language.as_deref(), Some("fra"));
    let a = audio(&r, 1);
    assert_eq!(
        (a.channels, a.sample_rate, a.profile),
        (Some(2), Some(48_000), Some(AudioProfile::AacLc))
    );
    // ffprobe: no stream is default.
    assert!(r.streams.iter().all(|s| !s.default));
}

#[test]
fn blu_ray_style_hevc_and_ac3() {
    // ffprobe: duration 2.005333, bit_rate 171574; id 0x1011, hevc, Main, 24/1; id 0x1100,
    // ac3, 48000, mono
    let r = report("pieria-ts", "hevc-ac3.m2ts");
    assert_eq!(r.duration_ns, Some(2_005_333_333));
    assert_eq!(r.bit_rate, Some(171_574));
    // ffprobe: start_time 1.478000
    assert_eq!(r.start_ns, Some(1_478_000_000));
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

#[test]
fn who_audio_is_for() {
    // ffprobe: three AAC streams; eng hearing_impaired, deu visual_impaired, fra neither.
    // ffmpeg writes ISO 639 audio types 2, 3 and 0 (undefined) for them.
    let r = report("pieria-ts", "aac-purposes.ts");
    let flags: Vec<_> = r
        .streams
        .iter()
        .map(|s| (s.language.as_deref(), s.hearing_impaired, s.visual_impaired))
        .collect();
    assert_eq!(
        flags,
        [
            (Some("eng"), Some(true), Some(false)),
            (Some("deu"), Some(false), Some(true)),
            (Some("fra"), None, None),
        ]
    );
    // ffprobe: start_time 1.400000. Its duration, 0.394733, and the tone's own 0.5 s both
    // differ from the report's: without video, the end is the last packet's start plus a whole
    // packet's length, and ffmpeg's audio packets hold about a third of a second.
    assert_eq!(r.start_ns, Some(1_400_000_000));
    assert_eq!(r.duration_ns, Some(743_044_444));
}

#[test]
fn blu_ray_lpcm() {
    // ffprobe: pcm_bluray, 96000, mono, 24 bits; start_time 1.400000, duration 0.052500
    let r = report("pieria-ts", "lpcm.m2ts");
    assert_eq!(r.streams[0].codec, Codec::Pcm);
    let a = audio(&r, 0);
    assert_eq!(
        (a.sample_rate, a.channels, a.bit_depth),
        (Some(96_000), Some(1), Some(24))
    );
    assert_eq!(r.start_ns, Some(1_400_000_000));
}

#[test]
fn he_aac_told_by_its_frames() {
    // ffprobe: aac, HE-AAC, 48000, stereo. ADTS's header gives the core, 24 kHz; the frames end
    // with SBR data.
    let r = report("pieria-ts", "he-aac.ts");
    let a = audio(&r, 0);
    assert_eq!(
        (a.profile, a.sample_rate, a.channels),
        (Some(AudioProfile::HeAac), Some(48_000), Some(2))
    );
}

#[test]
fn interlaced_mpeg2_video() {
    // ffprobe: mpeg2video, Main, level 8, 64x48, sample aspect ratio 4:3 (a 16:9 picture),
    // 25/1, field order tt
    let r = report("pieria-ts", "mpeg2-interlaced.ts");
    assert_eq!(r.streams[0].codec, Codec::Mpeg2Video);
    let v = video(&r, 0);
    assert_eq!((v.width, v.height), (64, 48));
    assert_eq!(v.sample_aspect_ratio, Some((4, 3)));
    assert_eq!(v.frame_rate, Some((25, 1)));
    assert_eq!((v.profile_name, v.level), (Some("Main"), Some(8)));
    assert_eq!(v.interlaced, Some(true));
}
