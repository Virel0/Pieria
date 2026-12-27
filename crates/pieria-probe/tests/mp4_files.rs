//! Describes the MP4 and QuickTime test files other crates' `tests/files/make.sh` made with
//! ffmpeg and Apple's encoders, and checks each field against what ffprobe reports for the same
//! file, noted beside each check.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

mod common;

use common::{audio, report, video};
use pieria_probe::speakers::{C, L, LFE1, LS, R, RS};
use pieria_probe::{
    AudioProfile, Chapter, Codec, Colour, Container, Details, DolbyVision, Hdr, Subtitle,
};

#[test]
fn h264_aac_and_timed_text() {
    // ffprobe: mov,mp4…, duration 1.000000, bit_rate 73576
    let r = report("pieria-mp4", "h264-aac-text.mp4");
    assert_eq!(r.container, Container::Mp4);
    assert_eq!(r.duration_ns, Some(1_000_000_000));
    assert_eq!(r.bit_rate, Some(73_576));
    // ffprobe: h264, Constrained Baseline, level 10, 64x48, 1:1, 24/1
    let v = video(&r, 0);
    assert_eq!(r.streams[0].codec, Codec::H264);
    assert_eq!((v.width, v.height, v.frame_rate), (64, 48, Some((24, 1))));
    assert_eq!(
        (v.profile_name, v.level, v.sample_aspect_ratio),
        (Some("Constrained Baseline"), Some(10), Some((1, 1)))
    );
    // ffprobe: aac, LC, 48000, stereo, language fra
    let a = audio(&r, 1);
    assert_eq!(
        (a.profile, a.sample_rate, a.channels),
        (Some(AudioProfile::AacLc), Some(48_000), Some(2))
    );
    assert_eq!(r.streams[1].language.as_deref(), Some("fra"));
    // ffprobe: mov_text, language und
    assert_eq!(r.streams[2].codec, Codec::MovText);
    assert_eq!(
        r.streams[2].details,
        Details::Subtitle(Subtitle { text: true })
    );
    assert_eq!(r.streams[2].language, None);
    // ffprobe: every stream default, as each track is enabled
    assert!(r.streams.iter().all(|s| s.default));
    assert_eq!(
        r.streams.iter().map(|s| s.id).collect::<Vec<_>>(),
        [1, 2, 3]
    );
}

#[test]
fn hevc_and_eac3() {
    // ffprobe: hevc, Main, level 30, 64x48, 24/1; eac3, 48000, 6 channels, 5.1(side)
    let r = report("pieria-mp4", "hevc-eac3.mp4");
    let v = video(&r, 0);
    assert_eq!(
        (v.profile_name, v.level, v.frame_rate),
        (Some("Main"), Some(30), Some((24, 1)))
    );
    let a = audio(&r, 1);
    assert_eq!(r.streams[1].codec, Codec::Eac3);
    assert_eq!(
        (a.sample_rate, a.channels, a.speakers, a.atmos),
        (
            Some(48_000),
            Some(6),
            Some(L | R | C | LS | RS | LFE1),
            Some(false)
        )
    );
}

#[test]
fn quicktime_with_pcm() {
    // ffprobe: duration 1.000000, bit_rate 225256; pcm_s16le, 48000, mono
    let r = report("pieria-mp4", "h264-pcm.mov");
    assert_eq!(r.container, Container::QuickTime);
    assert_eq!(r.bit_rate, Some(225_256));
    let a = audio(&r, 1);
    assert_eq!(r.streams[1].codec, Codec::Pcm);
    assert_eq!(
        (a.sample_rate, a.channels, a.bit_depth),
        (Some(48_000), Some(1), Some(16))
    );
}

#[test]
fn alac() {
    // ffprobe: duration 0.250000, bit_rate 175936; alac, 48000, mono, 16 bits
    let r = report("pieria-mp4", "alac.m4a");
    assert_eq!(r.duration_ns, Some(250_000_000));
    assert_eq!(r.bit_rate, Some(175_936));
    let a = audio(&r, 0);
    assert_eq!(r.streams[0].codec, Codec::Alac);
    assert_eq!(
        (a.sample_rate, a.channels, a.bit_depth),
        (Some(48_000), Some(1), Some(16))
    );
}

#[test]
fn fragmented_file() {
    // ffprobe: duration 1.006510, bit_rate 55184, both from the fragments; av1, Main, 64x48,
    // 24/1; opus, 48000, mono
    let r = report("pieria-mp4", "av1-opus-fragmented.mp4");
    assert_eq!(r.duration_ns, Some(1_006_510_416));
    assert_eq!(r.bit_rate, Some(55_184));
    let v = video(&r, 0);
    assert_eq!(
        (v.width, v.height, v.profile_name, v.frame_rate),
        (64, 48, Some("Main"), Some((24, 1)))
    );
    let a = audio(&r, 1);
    assert_eq!((a.sample_rate, a.channels), (Some(48_000), Some(1)));
}

#[test]
fn apple_video() {
    // ffprobe: h264, High, level 13, bt709, sample aspect ratio N/A
    let r = report("pieria-headers", "avc-apple.mov");
    assert_eq!(r.container, Container::QuickTime);
    let v = video(&r, 0);
    assert_eq!((v.profile_name, v.level), (Some("High"), Some(13)));
    assert_eq!(
        v.colour,
        Some(Colour {
            primaries: 1,
            transfer: 1,
            matrix: 1,
            full_range: Some(false)
        })
    );
    assert_eq!(v.sample_aspect_ratio, None);
    // ffprobe: hevc, Main 10, level 60, yuv420p10le
    let r = report("pieria-headers", "hevc-apple.mov");
    let v = video(&r, 0);
    assert_eq!(
        (v.profile_name, v.level, v.bit_depth),
        (Some("Main 10"), Some(60), Some(10))
    );
    // ffprobe: Dolby Vision profile 8, level 1, compatibility 4, over HLG
    let r = report("pieria-headers", "dv-apple.mov");
    let v = video(&r, 0);
    assert_eq!(
        v.dolby_vision,
        Some(DolbyVision {
            profile: 8,
            level: 1,
            compatibility: 4
        })
    );
    assert_eq!(v.hdr, Some(Hdr::Hlg));
}

#[test]
fn av1_with_hdr() {
    // ffprobe: av1, Main, 10 bits, bt2020 / smpte2084 / bt2020nc, tv range, 1:1
    let r = report("pieria-headers", "av1-hdr10.mp4");
    let v = video(&r, 0);
    assert_eq!((v.bit_depth, v.hdr), (Some(10), Some(Hdr::Pq)));
    assert_eq!(
        v.colour,
        Some(Colour {
            primaries: 9,
            transfer: 16,
            matrix: 9,
            full_range: Some(false)
        })
    );
    assert_eq!(v.sample_aspect_ratio, Some((1, 1)));
    // ffprobe: Dolby Vision profile 10, level 1, compatibility 4, over HLG
    let r = report("pieria-headers", "dv-av1.mp4");
    let v = video(&r, 0);
    assert_eq!(v.dolby_vision.map(|d| d.profile), Some(10));
    assert_eq!(v.hdr, Some(Hdr::Hlg));
}

#[test]
fn he_aac_decided_by_its_first_frame() {
    // ffmpeg copied AudioToolbox's ADTS frames into MP4 and Matroska behind a config of the
    // core alone, so the first frame's SBR data says HE-AAC, as ffmpeg decides it. ffprobe:
    // HE-AAC, 48000, stereo; and HE-AACv2, 44100, stereo for the mono core, whose SBR data
    // carries no parametric stereo: Pieria says HE-AAC, decoded to two channels as ffmpeg
    // decodes it.
    for container in ["m4a", "mka"] {
        for (name, rate) in [
            ("at-he-stereo-48k-clicks", 48_000),
            ("at-he-mono-44k-chirp", 44_100),
        ] {
            let r = report("pieria-aac", &format!("{name}.{container}"));
            let a = audio(&r, 0);
            assert_eq!(
                (a.profile, a.sample_rate, a.channels),
                (Some(AudioProfile::HeAac), Some(rate), Some(2)),
                "{name}.{container}"
            );
        }
    }
}

#[test]
fn aac_profiles_and_apple_languages() {
    // ffprobe: aac LC, HE-AAC, HE-AACv2 and ELD; 48000, stereo; language eng, which Apple's
    // files give as Macintosh language code 0
    for (name, profile) in [
        ("aac-he-apple.mp4", AudioProfile::HeAac),
        ("aac-hev2-apple.mp4", AudioProfile::HeAacV2),
        ("aac-eld-apple.mp4", AudioProfile::AacEld),
    ] {
        let r = report("pieria-headers", name);
        let a = audio(&r, 0);
        assert_eq!(
            (a.profile, a.sample_rate, a.channels),
            (Some(profile), Some(48_000), Some(2)),
            "{name}"
        );
        assert_eq!(r.streams[0].language.as_deref(), Some("eng"), "{name}");
    }
    // ffprobe: aac LC, 48000, 8 channels, 7.1
    let a = audio(&report("pieria-headers", "aac-7.1.mp4"), 0).clone();
    assert_eq!(
        (a.profile, a.channels),
        (Some(AudioProfile::AacLc), Some(8))
    );
    // ffprobe: aac LC, 3 channels, 2.1, from the program configuration
    let a = audio(&report("pieria-headers", "aac-2.1.mp4"), 0).clone();
    assert_eq!(
        (a.profile, a.channels),
        (Some(AudioProfile::AacLc), Some(3))
    );
}

#[test]
fn dolby_dts_flac_and_opus_audio() {
    // ffprobe: duration 0.098685; ac3, 44100, stereo
    let r = report("pieria-headers", "ac3-stereo.mp4");
    assert_eq!(r.duration_ns, Some(98_684_807));
    let a = audio(&r, 0);
    assert_eq!(
        (a.sample_rate, a.channels, a.speakers),
        (Some(44_100), Some(2), Some(L | R))
    );
    // ffprobe: dts, DTS, 44100, stereo
    let a = audio(&report("pieria-headers", "dts-stereo.mp4"), 0).clone();
    assert_eq!(
        (a.profile, a.sample_rate, a.channels),
        (Some(AudioProfile::Dts), Some(44_100), Some(2))
    );
    // ffprobe: flac, 48000, 6 channels, 24 bits
    let a = audio(&report("pieria-headers", "flac-5.1.mp4"), 0).clone();
    assert_eq!(
        (a.sample_rate, a.channels, a.bit_depth),
        (Some(48_000), Some(6), Some(24))
    );
    // ffprobe: opus, 48000, stereo
    let a = audio(&report("pieria-headers", "opus-stereo.mp4"), 0).clone();
    assert_eq!(
        (a.sample_rate, a.channels, a.speakers),
        (Some(48_000), Some(2), Some(L | R))
    );
}

#[test]
fn chapter_list() {
    // ffprobe: chapters 0–0.25 "Opening", 0.25–0.6 "Café scene", 0.6–1.0 "Credits"
    let r = report("pieria-mp4", "chapters.m4a");
    let chapter = |start_ns, end_ns, title: &str| Chapter {
        start_ns,
        end_ns: Some(end_ns),
        title: Some(title.to_owned()),
    };
    assert_eq!(
        r.chapters,
        [
            chapter(0, 250_000_000, "Opening"),
            chapter(250_000_000, 600_000_000, "Café scene"),
            chapter(600_000_000, 1_000_000_000, "Credits"),
        ]
    );
    // ffprobe: the chapter list's text track is a data stream, not subtitles.
    assert_eq!(r.streams.len(), 2);
    assert_eq!(r.streams[1].details, Details::Other);
    assert!(!r.streams[1].default, "ffprobe: not default");
    // A file without a chapter list has none.
    assert!(
        report("pieria-mp4", "h264-aac-text.mp4")
            .chapters
            .is_empty()
    );
}

#[test]
fn quicktime_sound_descriptions_1_and_2() {
    // ffprobe: aac, LC, 48000, mono, from a version 1 description with its esds in a wave
    // atom; pcm_s24le, 96000, mono, 24 bits, from a version 2 description.
    let r = report("pieria-mp4", "sound-descriptions.mov");
    assert_eq!(r.container, Container::QuickTime);
    let a = audio(&r, 0);
    assert_eq!(r.streams[0].codec, Codec::Aac);
    assert_eq!(
        (a.profile, a.sample_rate, a.channels),
        (Some(AudioProfile::AacLc), Some(48_000), Some(1))
    );
    let a = audio(&r, 1);
    assert_eq!(r.streams[1].codec, Codec::Pcm);
    assert_eq!(
        (a.sample_rate, a.channels, a.bit_depth),
        (Some(96_000), Some(1), Some(24))
    );
    // ffprobe: duration 1.000000, bit_rate 276496
    assert_eq!(r.duration_ns, Some(1_000_000_000));
    assert_eq!(r.bit_rate, Some(276_496));
}

#[test]
fn fragmented_after_samples_in_the_movie_atom() {
    // ffprobe: duration 2.083333, bit_rate 48480; h264 24/1. The movie header counts only the
    // samples in the movie atom, 1 second.
    let r = report("pieria-mp4", "h264-aac-fragmented.mp4");
    assert_eq!(r.duration_ns, Some(2_083_333_333));
    // ffprobe: start_time 0, the audio's; the video's first frame is shown at 0.083333.
    assert_eq!(r.start_ns, Some(0));
    assert_eq!(r.bit_rate, Some(48_480));
    assert_eq!(video(&r, 0).frame_rate, Some((24, 1)));
}

#[test]
fn dvd_subtitles() {
    // ffprobe: dvd_subtitle, from an `mp4s` description with object type 0xE0 in a `subp`
    // track.
    let r = report("pieria-subs", "dvd.mp4");
    assert_eq!(r.streams[0].codec, Codec::VobSub);
    assert_eq!(
        r.streams[0].details,
        pieria_probe::Details::Subtitle(pieria_probe::Subtitle { text: false })
    );
}

#[test]
fn alac_uses_the_cookie_even_when_the_entry_cannot_hold_the_rate() {
    for (name, rate, bits, speakers) in [
        ("ff-stereo24.m4a", 96_000, 24, L | R),
        ("af-stereo32.m4a", 192_000, 32, L | R),
        ("ff-surround.m4a", 8_000, 16, L | R | C | LS | RS | LFE1),
        ("ff.mka", 22_050, 16, L | R),
    ] {
        let r = report("pieria-alac", name);
        assert_eq!(r.streams[0].codec, Codec::Alac);
        let a = audio(&r, 0);
        assert_eq!(a.sample_rate, Some(rate), "{name}");
        assert_eq!(a.bit_depth, Some(bits), "{name}");
        assert_eq!(a.speakers, Some(speakers), "{name}");
        assert_eq!(a.channels, Some(speakers.count_ones()), "{name}");
    }
}
