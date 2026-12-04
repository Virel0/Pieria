//! Reads the files `tests/files/make.sh` made with ffmpeg, and checks what Pieria finds against
//! what ffprobe reports for the same files.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use pieria_core::Limits;
use pieria_mp4::{Entry, EntryKind, FourCc, Language, Movie, read};

fn path(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name)
}

fn open(name: &str) -> Movie {
    let file = std::fs::File::open(path(name)).unwrap();
    read(&file, &Limits::default()).unwrap()
}

fn extra<'a>(entry: &'a Entry, kind: &[u8; 4]) -> Option<&'a [u8]> {
    entry
        .extra
        .iter()
        .find(|a| a.kind == FourCc(*kind))
        .map(|a| a.data.as_slice())
}

#[test]
fn h264_aac_and_timed_text_with_the_movie_after_the_media() {
    let movie = open("h264-aac-text.mp4");
    assert!(!movie.fragmented);
    assert_eq!(movie.tracks.len(), 3);

    // ffprobe: avc1, 64x48, time_base=1/12288, extradata_size=37, handler_name=VideoHandler
    let video = &movie.tracks[0];
    assert_eq!(video.handler, FourCc(*b"vide"));
    assert_eq!(video.handler_name.as_deref(), Some("VideoHandler"));
    assert_eq!(video.timescale, 12_288);
    assert_eq!((video.width, video.height), (64, 48));
    let entry = &video.entries[0];
    assert_eq!(entry.format, FourCc(*b"avc1"));
    assert!(matches!(
        entry.kind,
        EntryKind::Video {
            width: 64,
            height: 48,
            ..
        }
    ));
    assert_eq!(extra(entry, b"avcC").map(<[u8]>::len), Some(37));

    // ffprobe: mp4a, 48000 Hz, 2 channels, language=fra
    let audio = &movie.tracks[1];
    assert_eq!(audio.language, Language::Iso639("fra".to_owned()));
    let entry = &audio.entries[0];
    assert_eq!(entry.format, FourCc(*b"mp4a"));
    assert!(matches!(
        entry.kind,
        EntryKind::Audio {
            channels: 2,
            sample_rate: 48_000,
            ..
        }
    ));
    assert!(extra(entry, b"esds").is_some());

    // ffprobe: tx3g, handler_name=SubtitleHandler
    let text = &movie.tracks[2];
    assert_eq!(text.entries[0].format, FourCc(*b"tx3g"));
    assert_eq!(text.handler_name.as_deref(), Some("SubtitleHandler"));
}

#[test]
fn hevc_and_e_ac_3_with_their_configuration_atoms() {
    let movie = open("hevc-eac3.mp4");
    // ffprobe: hvc1, extradata_size=2438
    let video = &movie.tracks[0].entries[0];
    assert_eq!(video.format, FourCc(*b"hvc1"));
    assert_eq!(extra(video, b"hvcC").map(<[u8]>::len), Some(2438));
    // ffprobe: ec-3, 48000 Hz (the entry's channel count is to be ignored, ETSI TS 102 366)
    let audio = &movie.tracks[1].entries[0];
    assert_eq!(audio.format, FourCc(*b"ec-3"));
    assert!(matches!(
        audio.kind,
        EntryKind::Audio {
            sample_rate: 48_000,
            ..
        }
    ));
    assert!(extra(audio, b"dec3").is_some());
}

#[test]
fn av1_and_opus_in_a_fragmented_file() {
    let movie = open("av1-opus-fragmented.mp4");
    assert!(movie.fragmented);
    // ffprobe: av01, extradata_size=17; Opus, extradata_size=19
    let video = &movie.tracks[0].entries[0];
    assert_eq!(video.format, FourCc(*b"av01"));
    assert_eq!(extra(video, b"av1C").map(<[u8]>::len), Some(17));
    let audio = &movie.tracks[1].entries[0];
    assert_eq!(audio.format, FourCc(*b"Opus"));
    assert!(extra(audio, b"dOps").is_some());
}

#[test]
fn alac_keeps_its_magic_cookie() {
    let movie = open("alac.m4a");
    let entry = &movie.tracks[0].entries[0];
    // ffprobe: alac, 48000 Hz, 1 channel
    assert_eq!(entry.format, FourCc(*b"alac"));
    assert!(matches!(
        entry.kind,
        EntryKind::Audio {
            channels: 1,
            sample_rate: 48_000,
            ..
        }
    ));
    assert!(extra(entry, b"alac").is_some());
}

#[test]
fn a_quicktime_file_with_a_version_0_sound_description() {
    let movie = open("h264-pcm.mov");
    assert_eq!(movie.major_brand, Some(FourCc(*b"qt  ")));
    // ffprobe: sowt, 48000 Hz, 1 channel; ffmpeg wrote sound description version 0, the
    // version these specifications describe.
    let audio = &movie.tracks[1].entries[0];
    assert_eq!(audio.format, FourCc(*b"sowt"));
    assert_eq!(
        audio.kind,
        EntryKind::Audio {
            channels: 1,
            sample_size: 16,
            sample_rate: 48_000
        }
    );
}

#[test]
fn a_file_cut_anywhere_reads_or_fails_without_panicking() {
    let whole = std::fs::read(path("hevc-eac3.mp4")).unwrap();
    for len in 0..whole.len() {
        let result = read(&whole[..len], &Limits::default());
        // The movie atom comes first and is long, so a file cut in its first hundred bytes
        // can't be read.
        if len < 100 {
            assert!(result.is_err(), "cut at {len}");
        }
    }
}
