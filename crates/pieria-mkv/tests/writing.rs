//! Copies Matroska and WebM test files, made by ffmpeg (and one put together by hand), through
//! [`pieria_mkv::copy`], and reads each copy back: the same title, tracks, chapters, tags and
//! attached files, segment links, and every frame with the same bytes, timestamp, keyframe flag,
//! duration, lace place, padding and block additions. A copy of the copy is the same bytes
//! again.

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
/// subtitles, chapters, tags, an attachment, zlib-compressed subtitle tracks, HDR metadata,
/// stereo and projection, block additions, and linked segments.
const FILES: &[&str] = &[
    "tests/files/h264-aac-srt.mkv",
    "tests/files/av1-opus.webm",
    "tests/files/hevc-hdr10.mkv",
    "tests/files/zlib-subs.mkv",
    "tests/files/hevc-mastering.mkv",
    "tests/files/vp9-hdr10plus.webm",
    "tests/files/vp9-alpha.webm",
    "tests/files/linked.mkv",
    "../pieria-remux/tests/files/audio-laced.mkv",
    "../pieria-remux/tests/files/video-laced.mkv",
    "../pieria-remux/tests/files/h264-bframes.mkv",
    "../pieria-remux/tests/files/hevc-open-gop.mkv",
    "../pieria-remux/tests/files/dolby-vision-7-fel.mkv",
    "../pieria-subs/tests/files/text-tracks.mkv",
    "../pieria-subs/tests/files/pgs.mkv",
    "../pieria-subs/tests/files/vobsub.mkv",
    "../pieria-audio/tests/files/vorbis.mka",
    // Tags in languages, by the older element, the BCP 47 one and both, some marked as default.
    "../pieria-probe/tests/files/tags-languages.mka",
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
        assert_eq!(
            (is.segment_uuid, is.prev_uuid, is.next_uuid),
            (was.segment_uuid, was.prev_uuid, was.next_uuid),
            "{name}"
        );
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

/// The source and its copy, read.
fn both(name: &str) -> (Matroska, Matroska, Vec<Frame>, Vec<Frame>) {
    let limits = Limits::default();
    let source = bytes(name);
    let copy = copied(&source);
    let (was, is) = (
        read(&source[..], &limits).unwrap(),
        read(&copy[..], &limits).unwrap(),
    );
    let (before, after) = (frames(&source, &was), frames(&copy, &is));
    (was, is, before, after)
}

#[test]
fn a_copy_keeps_hdr_metadata_chroma_siting_stereo_mode_and_rotation() {
    let (was, is, _, _) = both("tests/files/hevc-mastering.mkv");
    for mkv in [&was, &is] {
        let video = mkv.tracks[0].video.as_ref().unwrap();
        // ffmpeg's top_bottom: the left eye on top.
        assert_eq!(video.stereo_mode, 3);
        // ffmpeg writes the rotation as a rectangular projection's roll.
        let projection = video.projection.as_ref().unwrap();
        assert_eq!((projection.kind, projection.roll), (0, 90.0));
        let colour = video.colour.unwrap();
        assert_eq!((colour.max_cll, colour.max_fall), (Some(1000), Some(400)));
        assert_eq!(
            (colour.chroma_siting_horz, colour.chroma_siting_vert),
            (1, 1)
        );
        let m = colour.mastering.unwrap();
        assert_eq!(
            (m.red_x, m.red_y, m.white_x, m.white_y),
            (Some(0.68), Some(0.32), Some(0.3127), Some(0.329))
        );
        assert_eq!(
            (m.luminance_max, m.luminance_min),
            (Some(1000.0), Some(0.0001))
        );
    }
}

#[test]
fn a_copy_keeps_each_blocks_additions_and_the_tracks_mappings() {
    for (name, id, mapped) in [
        ("tests/files/vp9-hdr10plus.webm", 4, true),
        ("tests/files/vp9-alpha.webm", 1, false),
    ] {
        let (was, is, before, after) = both(name);
        for (mkv, frames) in [(&was, &before), (&is, &after)] {
            let track = &mkv.tracks[0];
            assert_eq!(track.max_block_addition_id, id, "{name}");
            assert_eq!(!track.block_additions.is_empty(), mapped, "{name}");
            assert_eq!(frames.len(), 24, "{name}");
            for f in frames.iter() {
                assert_eq!(f.additions.len(), 1, "{name}");
                assert_eq!(f.additions[0].id, id, "{name}");
                assert!(!f.additions[0].data.is_empty(), "{name}");
            }
        }
    }
}

#[test]
fn a_copy_keeps_segment_links_target_type_names_and_projections() {
    let (was, is, before, after) = both("tests/files/linked.mkv");
    for mkv in [&was, &is] {
        assert_eq!(
            (mkv.segment_uuid, mkv.prev_uuid, mkv.next_uuid),
            (Some([0x11; 16]), Some([0x22; 16]), Some([0x33; 16]))
        );
        let chapters = &mkv.chapters[0].chapters;
        let linked: Vec<_> = chapters.iter().map(|c| c.segment_uuid).collect();
        assert_eq!(linked, [None, Some([0x44; 16])]);
        let names: Vec<_> = mkv.tags.iter().map(|t| t.target_type.as_deref()).collect();
        assert_eq!(names, [Some("MOVIE"), Some("SUBTITLE")]);
        let video = mkv.tracks[0].video.as_ref().unwrap();
        let colour = video.colour.unwrap();
        assert_eq!(
            (
                colour.chroma_subsampling_horz,
                colour.chroma_subsampling_vert,
                colour.cb_subsampling_horz,
                colour.cb_subsampling_vert,
            ),
            (Some(1), Some(1), Some(0), Some(0))
        );
        let projection = video.projection.as_ref().unwrap();
        assert_eq!((projection.kind, projection.private.len()), (1, 20));
        assert_eq!((projection.yaw, projection.pitch), (45.0, -10.5));
        let subs = &mkv.tracks[1];
        assert_eq!(subs.max_block_addition_id, 2);
        assert_eq!(
            subs.block_additions[0].name.as_deref(),
            Some("Made-up notes")
        );
    }
    for frames in [&before, &after] {
        let ids: Vec<Vec<u64>> = frames
            .iter()
            .map(|f| f.additions.iter().map(|m| m.id).collect())
            .collect();
        assert_eq!(ids, [vec![1, 2], vec![2]]);
    }
}
