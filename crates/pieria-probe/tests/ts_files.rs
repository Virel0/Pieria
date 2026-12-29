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
    // ffprobe: start_time 1.400000, duration 0.394733: without video, the last PES packet's
    // time plus one AAC frame, not the tone's 0.5 s.
    assert_eq!(r.start_ns, Some(1_400_000_000));
    assert_eq!(r.duration_ns, Some(394_733_333));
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
    // The last packet's time plus its own 360 samples, rounded down to 337 ticks.
    assert_eq!(r.duration_ns, Some(52_500_000));
}

#[test]
fn frames_shown_before_the_first_packets_dont_end_the_stream() {
    // ffprobe: start_time 1.714667, duration 0.685333. Its first video packet is shown after
    // the B-frames stored behind it; read from the end, those had been taken for the latest.
    let r = report("pieria-ts", "copy-ac3.1.ts");
    assert_eq!(
        (r.start_ns, r.duration_ns),
        (Some(1_714_666_666), Some(685_333_333))
    );
}

#[test]
fn sound_past_the_video_counts() {
    // ffprobe: duration 1.109333; the video's 0.4, the sound's 1.109333.
    let r = report("pieria-probe", "sound-past-video.ts");
    assert_eq!(r.duration_ns, Some(1_109_333_333));
    let each: Vec<_> = r.streams.iter().map(|s| s.duration_ns).collect();
    assert_eq!(each, [Some(400_000_000), Some(1_109_333_333)]);
}

#[test]
fn mpeg_audio_gets_its_rate_and_channels_from_its_frames() {
    // A transport stream's tables say neither; ffprobe reads both from the frame header.
    use Codec::{Mp2, Mp3};
    for (crate_name, name, codec, rate, channels) in [
        ("pieria-audio", "mp2.ts", Mp2, 48_000, 2), // mp2, 48000, 2
        ("pieria-audio", "mp3.ts", Mp3, 32_000, 2), // mp3, 32000, 2
        ("pieria-audio", "mp3-22k.ts", Mp3, 22_050, 1), // mp3, 22050, 1: MPEG-2, mono
        ("pieria-remux", "audio-mp2-mkv.0.ts", Mp2, 22_050, 1), // mp2, 22050, 1
    ] {
        let r = report(crate_name, name);
        assert_eq!(r.streams[0].codec, codec, "{name}");
        let a = audio(&r, 0);
        assert_eq!(
            (a.sample_rate, a.channels),
            (Some(rate), Some(channels)),
            "{name}"
        );
    }
}

#[test]
fn audio_alone_ends_where_ffprobe_ends_it() {
    // ffprobe's durations: the last PES packet's time plus one frame for AAC, in ADTS and LATM
    // (2,048 samples with SBR), AC-3 and MPEG audio, whatever the packet holds, and nothing
    // for E-AC-3, DTS and Opus. The files hold 0.5 s of tone in packets of 0.37 s or so.
    for (name, ffprobe) in [
        ("aac.ts", 371_511_111),         // 0.371511
        ("aac-latm.ts", 371_511_111),    // 0.371511
        ("aac-he-mono.ts", 417_955_555), // 0.417956
        ("latm-he-v1.ts", 426_666_666),  // 0.426667
        ("ac3.ts", 384_000_000),         // 0.384000
        ("mp2.ts", 360_000_000),         // 0.360000
        ("mp3.ts", 396_000_000),         // 0.396000
        ("mp3-22k.ts", 391_833_333),     // 0.391833, 576 samples a frame
        ("eac3.ts", 336_000_000),        // 0.336000
        ("dts.ts", 448_000_000),         // 0.448000
        ("opus-5.1.ts", 500_000_000),    // 0.500000
    ] {
        assert_eq!(
            report("pieria-audio", name).duration_ns,
            Some(ffprobe),
            "{name}"
        );
    }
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

#[test]
fn blu_ray_presentation_graphics() {
    // ffprobe: hdmv_pgs_subtitle, id 0x1200, in a stream whose program registers HDMV.
    let r = report("pieria-subs", "pgs.m2ts");
    assert_eq!(r.container, Container::MpegTs);
    assert_eq!(
        (r.streams[0].id, &r.streams[0].codec),
        (0x1200, &Codec::Pgs)
    );
    assert_eq!(
        r.streams[0].details,
        pieria_probe::Details::Subtitle(pieria_probe::Subtitle { text: false })
    );
}
