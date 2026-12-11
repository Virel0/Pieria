//! Copies Matroska and WebM test files, made by ffmpeg (and one put together by hand), through
//! [`pieria_mkv::copy`], and reads each copy back: the same title, tracks, chapters, tags and
//! attached files, and every frame with the same bytes, timestamp, keyframe flag, duration,
//! lace place and padding. A copy of the copy is the same bytes again.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::io::Cursor;
use std::ops::ControlFlow;
use std::path::Path;

use pieria_core::Limits;
use pieria_mkv::{Frame, Matroska, copy, each_frame, read, read_attachment, read_cues};

/// Test files of this crate and of others that read Matroska: video with B-frames and open
/// groups of pictures, laced audio and video, codec delay and padding, text and picture
/// subtitles, chapters, tags, an attachment, and zlib-compressed subtitle tracks.
const FILES: &[&str] = &[
    "tests/files/h264-aac-srt.mkv",
    "tests/files/av1-opus.webm",
    "tests/files/hevc-hdr10.mkv",
    "tests/files/zlib-subs.mkv",
    "../pieria-remux/tests/files/audio-laced.mkv",
    "../pieria-remux/tests/files/video-laced.mkv",
    "../pieria-remux/tests/files/h264-bframes.mkv",
    "../pieria-remux/tests/files/hevc-open-gop.mkv",
    "../pieria-remux/tests/files/dolby-vision-7-fel.mkv",
    "../pieria-subs/tests/files/text-tracks.mkv",
    "../pieria-subs/tests/files/pgs.mkv",
    "../pieria-subs/tests/files/vobsub.mkv",
    "../pieria-audio/tests/files/vorbis.mka",
];

fn bytes(name: &str) -> Vec<u8> {
    std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join(name)).unwrap()
}

fn copied(data: &[u8]) -> Vec<u8> {
    let limits = Limits::default();
    let mkv = read(data, &limits).unwrap();
    copy(data, &mkv, Cursor::new(Vec::new()), &limits)
        .unwrap()
        .into_inner()
}

fn frames(data: &[u8], mkv: &Matroska) -> Vec<Frame> {
    let numbers: Vec<u64> = mkv.tracks.iter().map(|t| t.number).collect();
    let mut out = Vec::new();
    each_frame(data, mkv, &numbers, None, &Limits::default(), |f| {
        out.push(f);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    out
}

fn attachments(data: &[u8], mkv: &Matroska) -> Vec<(u64, String, String, Vec<u8>)> {
    mkv.attachments
        .iter()
        .map(|a| {
            let bytes = read_attachment(data, a, &Limits::default()).unwrap();
            (a.uid, a.name.clone(), a.media_type.clone(), bytes)
        })
        .collect()
}

#[test]
fn a_copy_reads_back_as_its_source() {
    let limits = Limits::default();
    for name in FILES {
        let source = bytes(name);
        let copy = copied(&source);
        let (was, is) = (
            read(&source[..], &limits).unwrap(),
            read(&copy[..], &limits).unwrap(),
        );
        assert_eq!(is.title, was.title, "{name}");
        assert_eq!(is.date_utc_ns, was.date_utc_ns, "{name}");
        assert_eq!(is.info.timestamp_scale, was.info.timestamp_scale, "{name}");
        let mut tracks = was.tracks.clone();
        // Frames come out of the reader restored, so the copy stores them uncompressed.
        tracks.iter_mut().for_each(|t| t.compression = None);
        assert_eq!(is.tracks, tracks, "{name}");
        assert_eq!(is.chapters, was.chapters, "{name}");
        assert_eq!(is.tags, was.tags, "{name}");
        assert_eq!(
            attachments(&copy, &is),
            attachments(&source, &was),
            "{name}"
        );
        let (before, after) = (frames(&source, &was), frames(&copy, &is));
        assert!(!before.is_empty(), "{name}");
        assert_eq!(after, before, "{name}");
        // Every video keyframe is cued.
        let keys = |m: &Matroska, f: &[Frame]| -> Vec<(i64, u64)> {
            let video: Vec<u64> = m
                .tracks
                .iter()
                .filter(|t| t.kind == pieria_mkv::TrackKind::Video)
                .map(|t| t.number)
                .collect();
            f.iter()
                .filter(|f| f.keyframe && video.contains(&f.track) && f.lace.index == 0)
                .map(|f| (f.timestamp, f.track))
                .collect()
        };
        let cued: Vec<(i64, u64)> = read_cues(&copy[..], &is, &limits)
            .unwrap()
            .iter()
            .filter(|c| {
                is.tracks
                    .iter()
                    .any(|t| t.number == c.track && t.video.is_some())
            })
            .map(|c| (i64::try_from(c.time).unwrap(), c.track))
            .collect();
        assert_eq!(cued, keys(&is, &after), "{name}");
        assert_eq!(copied(&copy), copy, "{name}: a copy of the copy");
    }
}

#[test]
fn the_copys_duration_is_its_sources() {
    for name in FILES {
        let source = bytes(name);
        let limits = Limits::default();
        let was = read(&source[..], &limits).unwrap();
        let is = read(&copied(&source)[..], &limits).unwrap();
        match was.info.duration_ns {
            Some(ns) => assert_eq!(is.info.duration_ns, Some(ns), "{name}"),
            // A file put together by hand may not say; the copy says where its frames end.
            None => assert!(is.info.duration_ns.is_some(), "{name}"),
        }
    }
}
