//! Reads the files `tests/files/make.sh` made with ffmpeg, and checks what Pieria finds against
//! what ffprobe reports for the same files.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use pieria_core::Limits;
use pieria_mp4::{
    Entry, EntryKind, FourCc, FragmentSample, Keyframe, Language, Movie, Sample, fragments,
    keyframes, read, samples,
};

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

#[test]
fn key_frames_sit_where_ffprobe_finds_them() {
    // ffprobe packets (pts, dts, size, pos): the video's only key frame is 0,0,1239,132; every
    // AAC packet is a key frame, 48 of them, the first -1024,-1024,84,48 (its pts and dts are
    // shifted by the edit list's 1024-tick start).
    let movie = open("h264-aac-text.mp4");
    let video = keyframes(&movie.tracks[0].sample_tables, &Limits::default()).unwrap();
    assert_eq!(
        video,
        [Keyframe {
            sample: 1,
            decode_time: 0,
            presentation_time: 0,
            offset: 132,
            size: 1239
        }]
    );
    let audio = keyframes(&movie.tracks[1].sample_tables, &Limits::default()).unwrap();
    assert_eq!(audio.len(), 48);
    assert_eq!(
        (audio[0].offset, audio[0].size, audio[0].decode_time),
        (48, 84, 0)
    );
    assert_eq!(movie.tracks[1].edits[0].media_time, Some(1024));
}

#[test]
fn hevc_key_frames_come_with_their_composition_offset_and_edit() {
    // ffprobe: the key frame is pts 0, dts -1024, size 424, at 4174, after the edit list moves
    // the media's time 1024 ticks earlier. Before the edit: decoded at 0, shown at 1024.
    let movie = open("hevc-eac3.mp4");
    let track = &movie.tracks[0];
    assert_eq!(track.edits[0].media_time, Some(1024));
    let keys = keyframes(&track.sample_tables, &Limits::default()).unwrap();
    assert_eq!(
        (
            keys[0].decode_time,
            keys[0].presentation_time,
            keys[0].offset,
            keys[0].size
        ),
        (0, 1024, 4174, 424)
    );
    // ffprobe: 24 video packets, one of them a key frame.
    assert_eq!(track.sample_tables.sizes.count(), 24);
    assert_eq!(keys.len(), 1);
}

#[test]
fn a_fragmented_files_tables_are_empty() {
    let movie = open("av1-opus-fragmented.mp4");
    assert!(
        keyframes(&movie.tracks[0].sample_tables, &Limits::default())
            .unwrap()
            .is_empty()
    );
}

#[test]
fn samples_in_the_movie_atom_then_in_fragments() {
    let file = std::fs::File::open(path("h264-aac-fragmented.mp4")).unwrap();
    let limits = Limits::default();
    let movie = read(&file, &limits).unwrap();
    assert!(movie.fragmented);
    let walked: Vec<FragmentSample> = fragments(&file, &movie, &limits)
        .collect::<Result<_, _>>()
        .unwrap();
    let count = |track| walked.iter().filter(|s| s.track == track).count();
    let in_tables = |i: usize| samples(&movie.tracks[i].sample_tables).unwrap().count();
    // ffprobe: 48 video packets and 95 audio packets in all; the first fragment's 24 and 44
    // are in the movie atom's tables.
    assert_eq!((in_tables(0), count(1)), (24, 24));
    assert_eq!((in_tables(1), count(2)), (44, 51));
    // ffprobe's 25th video packet: dts 12288, pts 13312, size 989, pos 7741, a key frame. It
    // carries on from the tables' 24 samples of 512 ticks, with no base offset in its header.
    let first = walked.iter().find(|s| s.track == 1).unwrap();
    assert_eq!(
        first.sample,
        Sample {
            number: 25,
            decode_time: 12_288,
            presentation_time: 13_312,
            offset: 7741,
            size: 989,
            sync: true,
        }
    );
    assert_eq!(first.duration, 512);
    // ffprobe's last audio packet: dts 99232, size 73, pos 12442.
    let last = walked.iter().rev().find(|s| s.track == 2).unwrap();
    assert_eq!(
        (
            last.sample.number,
            last.sample.decode_time,
            last.sample.size,
            last.sample.offset
        ),
        (95, 99_232, 73, 12_442)
    );
}

/// Every sample of the given tracks through `each_sample`.
fn all_samples(name: &str, tracks: &[u32], from: Option<u64>) -> Vec<pieria_mp4::TrackSample> {
    let file = std::fs::File::open(path(name)).unwrap();
    let movie = read(&file, &Limits::default()).unwrap();
    let mut out = Vec::new();
    pieria_mp4::each_sample(&file, &movie, tracks, from, &Limits::default(), |s| {
        out.push(s);
        Ok(std::ops::ControlFlow::Continue(()))
    })
    .unwrap();
    out
}

#[test]
fn reads_every_samples_data_in_file_order_from_the_tables() {
    // ffprobe lists 24 HEVC and 8 E-AC-3 packets; every size, keyframe flag, Adler-32 of the
    // data and duration matched, apart from the last E-AC-3 frame's duration, which the
    // file's time table gives as 1504 ticks where ffprobe says 1536.
    let got = all_samples("hevc-eac3.mp4", &[1, 2], None);
    let count = |t: u32| got.iter().filter(|s| s.track == t).count();
    assert_eq!((count(1), count(2)), (24, 8));
    assert!(
        got.windows(2)
            .all(|w| w[0].sample.offset < w[1].sample.offset)
    );
    assert!(got.iter().all(|s| s.data.len() == s.sample.size as usize));
    let audio: Vec<_> = got.iter().filter(|s| s.track == 2).collect();
    assert_eq!(audio.last().unwrap().duration, 1504);
    assert!(audio[..7].iter().all(|s| s.duration == 1536));
    let movie = open("hevc-eac3.mp4");
    let total: u64 = got
        .iter()
        .filter(|s| s.track == 1)
        .map(|s| u64::from(s.duration))
        .sum();
    let tables: u64 = movie.tracks[0]
        .sample_tables
        .times
        .iter()
        .map(|r| u64::from(r.count) * u64::from(r.duration))
        .sum();
    assert_eq!(total, tables);
    // The first sample's data is the file's bytes at its offset.
    let bytes = std::fs::read(path("hevc-eac3.mp4")).unwrap();
    let first = &got[0];
    let at = first.sample.offset as usize;
    assert_eq!(first.data, bytes[at..at + first.data.len()]);
}

#[test]
fn reads_fragments_samples_and_starts_where_asked() {
    // ffprobe lists 48 H.264 and 95 AAC packets, all matching as above.
    let got = all_samples("h264-aac-fragmented.mp4", &[1, 2], None);
    let count = |t: u32| got.iter().filter(|s| s.track == t).count();
    assert_eq!((count(1), count(2)), (48, 95));
    // From the second video keyframe's offset: only what's stored from there on.
    let keys: Vec<_> = got
        .iter()
        .filter(|s| s.track == 1 && s.sample.sync)
        .collect();
    let from = keys[1].sample.offset;
    let rest = all_samples("h264-aac-fragmented.mp4", &[1, 2], Some(from));
    assert_eq!(rest[0].sample, keys[1].sample);
    assert_eq!(
        rest.len(),
        got.iter().filter(|s| s.sample.offset >= from).count()
    );
    // One track only, and a stop after the first sample.
    assert!(
        all_samples("h264-aac-fragmented.mp4", &[2], None)
            .iter()
            .all(|s| s.track == 2)
    );
    let file = std::fs::File::open(path("h264-aac-fragmented.mp4")).unwrap();
    let movie = read(&file, &Limits::default()).unwrap();
    let mut seen = 0;
    pieria_mp4::each_sample(&file, &movie, &[1, 2], None, &Limits::default(), |_| {
        seen += 1;
        Ok(std::ops::ControlFlow::Break(()))
    })
    .unwrap();
    assert_eq!(seen, 1);
    let missing = pieria_mp4::each_sample(&file, &movie, &[9], None, &Limits::default(), |_| {
        Ok(std::ops::ControlFlow::Continue(()))
    });
    assert!(missing.is_err());
}
