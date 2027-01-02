//! Describes the Matroska and WebM test files other crates' `tests/files/make.sh` made with
//! ffmpeg (and, for Dolby Vision, Apple's encoder), and checks each field against what ffprobe
//! reports for the same file, noted beside each check.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

mod common;

use common::{audio, report, video};
use pieria_core::Limits;
use pieria_probe::speakers::{C, L, LFE1, LS, R, RS};
use pieria_probe::{AudioProfile, Chroma, Codec, Container, DolbyVision, Hdr, probe};

#[test]
fn h264_aac_and_subrip() {
    // ffprobe: duration 1.021, bit_rate 65598
    let r = report("pieria-mkv", "h264-aac-srt.mkv");
    assert_eq!(r.container, Container::Matroska);
    assert_eq!(r.duration_ns, Some(1_021_000_000));
    assert!(r.bit_rate.unwrap().abs_diff(65_598) <= 1);
    // ffprobe: start_time 0
    assert_eq!(r.start_ns, Some(0));
    // ffprobe: h264, Constrained Baseline, level 10, 64x48, yuv420p, progressive, 24/1
    let v = video(&r, 0);
    assert_eq!(r.streams[0].codec, Codec::H264);
    assert_eq!((v.width, v.height, v.frame_rate), (64, 48, Some((24, 1))));
    assert_eq!(
        (v.profile_name, v.level, v.bit_depth, v.chroma),
        (
            Some("Constrained Baseline"),
            Some(10),
            Some(8),
            Some(Chroma::Yuv420)
        )
    );
    assert_eq!((v.interlaced, v.hdr), (Some(false), None));
    // ffprobe: aac, LC, 48000 Hz, 2 channels, language fra, title Stereo
    let a = audio(&r, 1);
    assert_eq!(r.streams[1].codec, Codec::Aac);
    assert_eq!(
        (a.profile, a.sample_rate, a.channels),
        (Some(AudioProfile::AacLc), Some(48_000), Some(2))
    );
    assert_eq!(a.bit_depth, None);
    assert_eq!(r.streams[1].language.as_deref(), Some("fra"));
    assert_eq!(r.streams[1].title.as_deref(), Some("Stereo"));
    // ffprobe: subrip, forced, language jpn
    assert_eq!(r.streams[2].codec, Codec::SubRip);
    assert!(r.streams[2].forced);
    assert_eq!(r.streams[2].language.as_deref(), Some("jpn"));
    // ffprobe lists the attached file as a fourth stream (codec unknown); the report keeps
    // attachments apart from the three tracks.
    assert_eq!((r.streams.len(), r.attachments.len()), (3, 1));
}

#[test]
fn hevc_hdr10() {
    // ffprobe: hevc, Main 10, level 30, yuv420p10le, smpte2084, bt2020, tv, 24/1
    let r = report("pieria-mkv", "hevc-hdr10.mkv");
    let v = video(&r, 0);
    assert_eq!(
        (v.profile_name, v.level, v.bit_depth),
        (Some("Main 10"), Some(30), Some(10))
    );
    assert_eq!((v.hdr, v.frame_rate), (Some(Hdr::Pq), Some((24, 1))));
    let c = v.colour.unwrap();
    assert_eq!(
        (c.primaries, c.transfer, c.full_range),
        (9, 16, Some(false))
    );
}

#[test]
fn av1_and_opus_in_webm() {
    // ffprobe: av1, Main, level 0, 64x48, yuv420p, no colour description; opus, 48000, mono
    let r = report("pieria-mkv", "av1-opus.webm");
    assert_eq!(r.container, Container::WebM);
    let v = video(&r, 0);
    assert_eq!(
        (v.profile_name, v.level, v.width, v.height),
        (Some("Main"), Some(0), 64, 48)
    );
    assert_eq!(
        (v.bit_depth, v.chroma, v.hdr),
        (Some(8), Some(Chroma::Yuv420), None)
    );
    let a = audio(&r, 1);
    assert_eq!(
        (a.sample_rate, a.channels, a.speakers),
        (Some(48_000), Some(1), Some(C))
    );
}

#[test]
fn av1_in_full_range_bt709() {
    // ffprobe: av1, 128x96, bt709, pc range
    let r = report("pieria-headers", "av1-full-range.mkv");
    let c = video(&r, 0).colour.unwrap();
    assert_eq!(
        (c.primaries, c.transfer, c.matrix, c.full_range),
        (1, 1, 1, Some(true))
    );
}

#[test]
fn h264_high_4_2_2_and_hevc_4_4_4() {
    // ffprobe: h264, High 4:2:2, level 10, yuv422p
    let r = report("pieria-headers", "avc-high422.mkv");
    let v = video(&r, 0);
    assert_eq!(
        (v.profile_name, v.level, v.chroma),
        (Some("High 4:2:2"), Some(10), Some(Chroma::Yuv422))
    );
    // ffprobe: hevc, Rext (H.265's format range extensions profile), level 30, yuv444p
    let r = report("pieria-headers", "hevc-444.mkv");
    let v = video(&r, 0);
    assert_eq!(
        (v.profile, v.profile_name),
        (Some(4), Some("Format range extensions"))
    );
    assert_eq!((v.level, v.chroma), (Some(30), Some(Chroma::Yuv444)));
}

#[test]
fn dolby_vision_8_4_over_hlg() {
    // ffprobe: hevc, Main 10, arib-std-b67, bt2020; DOVI profile 8, level 1, compatibility 4
    let r = report("pieria-headers", "dv-hevc.mkv");
    let v = video(&r, 0);
    assert_eq!(v.hdr, Some(Hdr::Hlg));
    assert_eq!(
        v.dolby_vision,
        Some(DolbyVision {
            profile: 8,
            level: 1,
            compatibility: 4
        })
    );
    assert!(r.streams[0].default, "ffprobe: default");
}

#[test]
fn aac_flac_and_opus_audio() {
    // ffprobe: aac, LC, 44100, stereo
    let r = report("pieria-headers", "aac-stereo.mkv");
    let a = audio(&r, 0);
    assert_eq!(
        (a.profile, a.sample_rate, a.channels),
        (Some(AudioProfile::AacLc), Some(44_100), Some(2))
    );
    // ffprobe: flac, 44100, stereo, 24 bits
    let r = report("pieria-headers", "flac-24.mkv");
    let a = audio(&r, 0);
    assert_eq!(
        (a.sample_rate, a.channels, a.bit_depth, a.speakers),
        (Some(44_100), Some(2), Some(24), Some(L | R))
    );
    // ffprobe: opus, 48000, 6 channels, 5.1
    let r = report("pieria-headers", "opus-5.1.mkv");
    let a = audio(&r, 0);
    assert_eq!(
        (a.channels, a.speakers),
        (Some(6), Some(L | R | C | LS | RS | LFE1))
    );
}

#[test]
fn refuses_what_it_cant_describe_yet() {
    assert!(probe(&b"\0\0\0\x18ftypisom"[..], &Limits::default()).is_err());
    assert!(probe(&b"\x1A\x45"[..], &Limits::default()).is_err());
}

#[test]
fn truehd_without_atmos() {
    // ffprobe: truehd, profile unknown (no Atmos), 48000 Hz, 6 channels, 24 bits
    let r = report("pieria-headers", "truehd-5.1.mkv");
    assert_eq!(r.streams[0].codec, Codec::TrueHd);
    let a = audio(&r, 0);
    assert_eq!(
        (a.sample_rate, a.channels, a.bit_depth),
        (Some(48_000), Some(6), Some(24))
    );
    assert_eq!(a.speakers, Some(L | R | C | LFE1 | LS | RS));
    assert_eq!(a.atmos, Some(false));
}

#[test]
fn mpeg_1_video_in_every_container_that_takes_it() {
    // ffprobe: mpeg1video 64x48 30000/1001 yuv420p progressive, has_b_frames 1, in each; the
    // transport stream's type is MPEG-2's, and ffprobe gives its pixels as 178:163.
    for name in [
        "mpeg1.avi",
        "mpeg1.mkv",
        "mpeg1.mov",
        "mpeg1.mp4",
        "mpeg1.ts",
    ] {
        let r = report("pieria-probe", name);
        assert_eq!(r.streams[0].codec, Codec::Mpeg1Video, "{name}");
        let v = video(&r, 0);
        assert_eq!((v.width, v.height), (64, 48), "{name}");
        assert_eq!(v.average_frame_rate, Some((30_000, 1001)), "{name}");
        assert_eq!(
            (v.chroma, v.interlaced, v.reorder_frames),
            (Some(Chroma::Yuv420), Some(false), Some(1)),
            "{name}"
        );
    }
    let r = report("pieria-probe", "mpeg1.ts");
    assert_eq!(video(&r, 0).sample_aspect_ratio, Some((178, 163)));
}

#[test]
fn only_h264_that_cant_hold_fields_is_said_to_be_of_frames() {
    for (name, frames_only) in [
        ("h264-in-stream.mkv", true),
        ("h264-in-stream.mp4", true),
        ("film-in-fields.mp4", false),
        ("film-in-fields.ts", false),
        ("mpeg1.ts", false),
    ] {
        let r = report("pieria-probe", name);
        assert_eq!(video(&r, 0).frames_only, frames_only, "{name}");
    }
}

#[test]
fn film_coded_as_if_interlaced_is_not() {
    // ffprobe -show_frames: interlaced_frame 0 for every frame of the first two, 1 for the third's.
    for (name, interlaced) in [
        ("film-in-fields.mp4", false),
        ("film-in-fields.ts", false),
        ("rates-fields.ts", true),
    ] {
        let r = report("pieria-probe", name);
        assert_eq!(video(&r, 0).interlaced, Some(interlaced), "{name}");
    }
}
