//! Reads the files `tests/files/make.sh` made with ffmpeg, and checks what Pieria finds against
//! what ffprobe reports for the same files.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;

use pieria_core::Limits;
use pieria_mkv::{
    DocType, Interlacing, Matroska, TagValue, TrackKind, each_frame, first_frames,
    keyframe_timestamps, read, read_cues,
};

fn open(name: &str) -> Matroska {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name);
    let file = std::fs::File::open(path).unwrap();
    read(&file, &Limits::default()).unwrap()
}

#[test]
fn h264_aac_and_subrip_with_languages_names_and_flags() {
    let mkv = open("h264-aac-srt.mkv");
    assert_eq!(mkv.doc_type, DocType::Matroska);
    // ffprobe: duration=1.021000
    assert_eq!(mkv.info.duration_ns, Some(1_021_000_000));
    assert_eq!(mkv.tracks.len(), 3);

    let video = &mkv.tracks[0];
    assert_eq!(
        (video.kind, video.codec_id.as_str()),
        (TrackKind::Video, "V_MPEG4/ISO/AVC")
    );
    // ffprobe: width=64, height=48, extradata_size=37
    let picture = video.video.as_ref().unwrap();
    assert_eq!((picture.pixel_width, picture.pixel_height), (64, 48));
    assert_eq!(video.codec_private.len(), 37);

    let audio = &mkv.tracks[1];
    assert_eq!(
        (audio.kind, audio.codec_id.as_str()),
        (TrackKind::Audio, "A_AAC")
    );
    // ffprobe: sample_rate=48000, channels=2, extradata_size=5, language=fra, title=Stereo
    let samples = audio.audio.as_ref().unwrap();
    assert_eq!(
        (samples.sampling_frequency, samples.channels),
        (48_000.0, 2)
    );
    assert_eq!(audio.codec_private.len(), 5);
    assert_eq!(audio.language, "fra");
    assert_eq!(audio.name.as_deref(), Some("Stereo"));

    let subs = &mkv.tracks[2];
    assert_eq!(
        (subs.kind, subs.codec_id.as_str()),
        (TrackKind::Subtitle, "S_TEXT/UTF8")
    );
    // ffprobe: language=jpn, disposition forced=1, default=0 on every stream
    assert_eq!(subs.language, "jpn");
    assert!(subs.forced);
    assert!(mkv.tracks.iter().all(|t| !t.default && t.enabled));
}

#[test]
fn av1_and_opus_in_webm_with_opus_delays() {
    let mkv = open("av1-opus.webm");
    assert_eq!(mkv.doc_type, DocType::WebM);
    // ffprobe: duration=1.008000
    assert_eq!(mkv.info.duration_ns, Some(1_008_000_000));
    assert_eq!(mkv.tracks[0].codec_id, "V_AV1");
    // ffprobe: extradata_size=17 (the AV1 configuration record)
    assert_eq!(mkv.tracks[0].codec_private.len(), 17);
    let opus = &mkv.tracks[1];
    assert_eq!(opus.codec_id, "A_OPUS");
    // ffprobe: sample_rate=48000, channels=1, extradata_size=19 (the OpusHead)
    let samples = opus.audio.as_ref().unwrap();
    assert_eq!(
        (samples.sampling_frequency, samples.channels),
        (48_000.0, 1)
    );
    assert_eq!(&opus.codec_private[..8], b"OpusHead");
    // Opus's 312-sample pre-skip at 48 kHz is 6.5 ms; its seek pre-roll is 80 ms (RFC 7845).
    assert_eq!(
        (opus.codec_delay_ns, opus.seek_pre_roll_ns),
        (6_500_000, 80_000_000)
    );
}

#[test]
fn hevc_marked_as_hdr10() {
    let mkv = open("hevc-hdr10.mkv");
    let track = &mkv.tracks[0];
    assert_eq!(track.codec_id, "V_MPEGH/ISO/HEVC");
    let picture = track.video.as_ref().unwrap();
    assert_eq!(picture.interlacing, Interlacing::Progressive);
    // ffprobe: color_transfer=smpte2084, color_primaries=bt2020, color_space=bt2020nc,
    // color_range=tv; in H.273's numbers 16, 9 and 9, and Matroska's range 1 (broadcast).
    let colour = picture.colour.unwrap();
    assert_eq!(
        (
            colour.transfer_characteristics,
            colour.primaries,
            colour.matrix_coefficients,
            colour.range
        ),
        (16, 9, 9, 1)
    );
}

#[test]
fn a_file_cut_anywhere_reads_or_fails_without_panicking() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/h264-aac-srt.mkv");
    let whole = std::fs::read(path).unwrap();
    for len in 0..whole.len() {
        let result = read(&whole[..len], &Limits::default());
        // The track list ends well past the first hundred bytes, so a file cut that early
        // can't be read.
        if len < 100 {
            assert!(result.is_err(), "cut at {len}");
        }
    }
}

#[test]
fn chapters_an_attachment_and_duration_tags() {
    let mkv = open("h264-aac-srt.mkv");
    // ffprobe: chapter 1 0.000000–0.500000 "Opening", chapter 2 0.500000–1.000000 "Ending"
    let chapters = &mkv.chapters[0].chapters;
    assert_eq!(chapters.len(), 2);
    assert_eq!(
        (chapters[0].start_ns, chapters[0].end_ns),
        (0, Some(500_000_000))
    );
    assert_eq!(chapters[0].titles[0].text, "Opening");
    assert_eq!(
        (chapters[1].start_ns, chapters[1].end_ns),
        (500_000_000, Some(1_000_000_000))
    );
    assert_eq!(chapters[1].titles[0].text, "Ending");

    // ffprobe: an attachment stream with filename=notes.txt, mimetype=text/plain
    let notes = &mkv.attachments[0];
    assert_eq!(
        (notes.name.as_str(), notes.media_type.as_str()),
        ("notes.txt", "text/plain")
    );
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/h264-aac-srt.mkv");
    let file = std::fs::File::open(path).unwrap();
    let bytes = pieria_mkv::read_attachment(&file, notes, &Limits::default()).unwrap();
    assert_eq!(bytes, b"A made-up attachment.\n");

    // ffprobe: DURATION=00:00:01.000000000 for the video, 00:00:01.021000000 for the audio
    let duration_of = |uid: Option<u64>| {
        mkv.tags
            .iter()
            .filter(|t| uid.is_some_and(|uid| t.track_uids.contains(&uid)))
            .flat_map(|t| &t.simple_tags)
            .find(|s| s.name == "DURATION")
            .map(|s| s.value.clone())
    };
    let text = |s: &str| Some(TagValue::String(s.to_owned()));
    assert_eq!(duration_of(mkv.tracks[0].uid), text("00:00:01.000000000"));
    assert_eq!(duration_of(mkv.tracks[1].uid), text("00:00:01.021000000"));
}

#[test]
fn every_cue_points_at_a_cluster_holding_its_track() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/h264-aac-srt.mkv");
    let file = std::fs::File::open(path).unwrap();
    let mkv = read(&file, &Limits::default()).unwrap();
    let cues = read_cues(&file, &mkv, &Limits::default()).unwrap();
    assert!(!cues.is_empty());
    assert_eq!(cues[0].time, 0, "the first keyframe starts the file");
    let mut header = [0; 4];
    for cue in &cues {
        pieria_core::read_exact_at(&file, cue.cluster_at, &mut header).unwrap();
        // A cluster's ID: 0x1F43B675.
        assert_eq!(header, [0x1F, 0x43, 0xB6, 0x75], "cue at {}", cue.time);
        assert!(mkv.tracks.iter().any(|t| t.number == cue.track));
    }
}

fn file(name: &str) -> std::fs::File {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name);
    std::fs::File::open(path).unwrap()
}

#[test]
fn frames_agree_with_ffprobes_packets() {
    // ffprobe's first packets: audio pts -21 size 84, video pts 0 size 1239 key, audio pts 0
    // size 124, video pts 42 size 9 (milliseconds). ffprobe takes each track's CodecDelay off
    // its blocks' timestamps; the frames keep the timestamps as stored, so the audio's are
    // ffprobe's plus the AAC encoder's 21.333 ms, rounded as ffprobe rounds them.
    let f = file("h264-aac-srt.mkv");
    let mkv = read(&f, &Limits::default()).unwrap();
    let (video, audio) = (mkv.tracks[0].number, mkv.tracks[1].number);
    assert_eq!(mkv.tracks[1].codec_delay_ns, 21_333_333);
    let got = first_frames(&f, &mkv, &[video, audio], 2, &Limits::default()).unwrap();
    let summary: Vec<_> = got
        .iter()
        .map(|f| (f.track == video, f.timestamp, f.data.len(), f.keyframe))
        .collect();
    assert_eq!(
        summary,
        [
            (false, -21 + 21, 84, true),
            (true, 0, 1239, true),
            (false, 21, 124, true),
            (true, 42, 9, false),
        ]
    );
    // The video frame is length-prefixed H.264: its NAL units end exactly at its end.
    let frame = &got[1].data;
    let mut at = 0;
    while at < frame.len() {
        at += 4 + u32::from_be_bytes(frame[at..at + 4].try_into().unwrap()) as usize;
    }
    assert_eq!(at, frame.len());

    // ffprobe: 48 audio packets, every one a keyframe.
    let all = first_frames(&f, &mkv, &[audio], 1000, &Limits::default()).unwrap();
    assert_eq!(all.len(), 48);
}

#[test]
fn keyframes_agree_with_ffprobes_packets() {
    // ffprobe: one keyframe in each video stream, at 0; every Opus packet a keyframe.
    for name in ["h264-aac-srt.mkv", "av1-opus.webm", "hevc-hdr10.mkv"] {
        let f = file(name);
        let mkv = read(&f, &Limits::default()).unwrap();
        let video = mkv.tracks[0].number;
        let keys = keyframe_timestamps(&f, &mkv, video, &Limits::default()).unwrap();
        assert_eq!(keys, [0], "{name}");
    }
    // The first Opus packet's pts is -7 to ffprobe: 0 as stored, less the 6.5 ms CodecDelay.
    let f = file("av1-opus.webm");
    let mkv = read(&f, &Limits::default()).unwrap();
    assert_eq!(mkv.tracks[1].codec_delay_ns, 6_500_000);
    let opus = keyframe_timestamps(&f, &mkv, mkv.tracks[1].number, &Limits::default()).unwrap();
    assert_eq!((opus.len(), opus[0]), (51, 0));
}

#[test]
fn zlib_compressed_subtitles_agree_with_ffprobes_packets() {
    let f = file("zlib-subs.mkv");
    let mkv = read(&f, &Limits::default()).unwrap();
    // ffprobe: extradata_size=492 for the ASS track, its header decompressed.
    let ass = &mkv.tracks[1];
    assert_eq!(ass.codec_private.len(), 492);
    assert!(ass.codec_private.starts_with(b"[Script Info]\n"));
    assert!(mkv.tracks[0].codec_private.is_empty());
    let mut got = Vec::new();
    each_frame(&f, &mkv, &[1, 2], None, &Limits::default(), |frame| {
        got.push((frame.track, frame.timestamp, frame.duration, frame.data));
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    // ffprobe -show_packets -show_data: each packet's data, decompressed.
    let want: [(u64, i64, Option<u64>, &[u8]); 4] = [
        (1, 0, Some(500), b"First line"),
        (2, 0, Some(500), b"0,0,Default,,0,0,0,,First line"),
        (1, 500, Some(500), b"Second line"),
        (2, 500, Some(500), b"1,0,Default,,0,0,0,,Second line"),
    ];
    let want: Vec<_> = want
        .into_iter()
        .map(|(t, ts, d, data)| (t, ts, d, data.to_vec()))
        .collect();
    assert_eq!(got, want);
    let first = first_frames(&f, &mkv, &[1], 5, &Limits::default()).unwrap();
    assert_eq!(first.len(), 2);
    assert_eq!(first[1].data, b"Second line");
}
