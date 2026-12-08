//! Runs `pieria remux` without `--video` on the audio files `pieria-remux`'s
//! `tests/files/make.sh` made, and checks each segment against the one ffmpeg's HLS muxer made
//! of the same file with Melete's copy options and no video, byte for byte, and the list's
//! lengths against ffmpeg's list.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn file(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-remux/tests/files")
        .join(name)
}

fn scratch(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("pieria-remux-audio-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn pieria(args: &[&std::ffi::OsStr]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pieria"))
        .args(args)
        .output()
        .unwrap()
}

/// `ts` without its service description table's packets (packet ID 0x11): DVB's, holding
/// only names, which Pieria doesn't write.
fn without_service_table(ts: &[u8]) -> Vec<u8> {
    ts.chunks(188)
        .filter(|p| u16::from_be_bytes([p[1] & 0x1F, p[2]]) != 0x11)
        .flatten()
        .copied()
        .collect()
}

/// The lengths a list gives its segments.
fn lengths(list: &str) -> Vec<&str> {
    list.lines()
        .filter_map(|l| l.strip_prefix("#EXTINF:"))
        .collect()
}

/// Each file, and the starts ffmpeg's `-hls_time 1` cut it at: its first frame's time and
/// every whole second after, in nanoseconds.
const FILES: [(&str, &str, &str); 6] = [
    // 44.1 kHz in milliseconds, counted in samples, with a gap where counting starts again.
    (
        "audio-aac.mkv",
        "audio-aac-mkv",
        "-23000000,977000000,1977000000",
    ),
    (
        "audio-aac.mp4",
        "audio-aac-mp4",
        "-21333333,978666667,1978666667",
    ),
    // A codec delay of 5.8 ms, rounded to 6.
    (
        "audio-ac3.mkv",
        "audio-ac3-mkv",
        "-6000000,994000000,1994000000",
    ),
    (
        "audio-eac3.mp4",
        "audio-eac3-mp4",
        "-5333333,994666667,1994666667",
    ),
    // Below 32 kHz: MPEG-2 audio's stream type.
    (
        "audio-mp3.mkv",
        "audio-mp3-mkv",
        "-50000000,950000000,1950000000",
    ),
    // Laced four frames to a block, the last four lasting 128 ms.
    (
        "audio-laced.mkv",
        "audio-laced-mkv",
        "0,1000000000,2000000000",
    ),
];

#[test]
fn copies_audio_alone_as_ffmpeg_does_byte_for_byte() {
    for (source, name, starts) in FILES {
        let dir = scratch(name);
        let path = file(source);
        let args: [&std::ffi::OsStr; 7] = [
            "remux".as_ref(),
            path.as_os_str(),
            dir.as_os_str(),
            "--audio".as_ref(),
            "0".as_ref(),
            "--starts".as_ref(),
            starts.as_ref(),
        ];
        let out = pieria(&args);
        assert!(out.status.success(), "{name}: {:?}", out.stderr);
        let theirs: Vec<Vec<u8>> = (0..)
            .map_while(|n| std::fs::read(file(&format!("{name}.{n}.ts"))).ok())
            .collect();
        assert_eq!(theirs.len(), 3, "{name}: ffmpeg's segments");
        for (n, theirs) in theirs.iter().enumerate() {
            let ours = std::fs::read(dir.join(format!("seg{n}.ts"))).unwrap();
            assert!(ours == without_service_table(theirs), "{name}, segment {n}");
        }
        assert!(!dir.join("seg3.ts").exists(), "{name}");
        let list = std::fs::read_to_string(dir.join("segments.m3u8")).unwrap();
        let ffmpeg = std::fs::read_to_string(file(&format!("{name}.m3u8"))).unwrap();
        assert_eq!(lengths(&list), lengths(&ffmpeg), "{name}");
        assert!(list.ends_with("#EXT-X-ENDLIST\n"), "{name}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn copies_aac_in_latm_as_ffmpeg_does() {
    // ffmpeg's A_MS/ACM track of LOAS frames: written as they are, stream type 0x11, in
    // private stream 1's PES packets.
    let name = "audio-latm-mkv";
    let dir = scratch(name);
    let path = file("audio-latm.mkv");
    let out = pieria(&[
        "remux".as_ref(),
        path.as_os_str(),
        dir.as_os_str(),
        "--audio".as_ref(),
        "0".as_ref(),
        "--starts".as_ref(),
        "0,1000000000,2000000000".as_ref(),
    ]);
    assert!(out.status.success(), "{name}: {:?}", out.stderr);
    for n in 0..3 {
        let ours = std::fs::read(dir.join(format!("seg{n}.ts"))).unwrap();
        let theirs = std::fs::read(file(&format!("{name}.{n}.ts"))).unwrap();
        assert!(
            ours == without_service_table(&theirs),
            "{name}, segment {n}"
        );
    }
    let list = std::fs::read_to_string(dir.join("segments.m3u8")).unwrap();
    let ffmpeg = std::fs::read_to_string(file(&format!("{name}.m3u8"))).unwrap();
    assert_eq!(lengths(&list), lengths(&ffmpeg), "{name}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn lists_lengths_as_ffmpeg_does_where_the_codecs_frame_isnt_enough() {
    // MP2 at 22.05 kHz that ffmpeg named MP3 in Matroska: its frames hold 1,152 samples, not
    // MP3's 576, but a segment's first frame still counts as MP3's. AAC in M4A whose first
    // sample lasts 1,036 samples: a segment's first frame counts as that.
    for (source, name, starts) in [
        (
            "audio-mp2.mkv",
            "audio-mp2-mkv",
            "-22000000,978000000,1978000000",
        ),
        (
            "audio-late.m4a",
            "audio-late-m4a",
            "0,1000000000,2000000000",
        ),
    ] {
        let dir = scratch(name);
        let path = file(source);
        let out = pieria(&[
            "remux".as_ref(),
            path.as_os_str(),
            dir.as_os_str(),
            "--audio".as_ref(),
            "0".as_ref(),
            "--starts".as_ref(),
            starts.as_ref(),
        ]);
        assert!(out.status.success(), "{name}: {:?}", out.stderr);
        for n in 0..3 {
            let ours = std::fs::read(dir.join(format!("seg{n}.ts"))).unwrap();
            let theirs = std::fs::read(file(&format!("{name}.{n}.ts"))).unwrap();
            assert!(
                ours == without_service_table(&theirs),
                "{name}, segment {n}"
            );
        }
        let list = std::fs::read_to_string(dir.join("segments.m3u8")).unwrap();
        let ffmpeg = std::fs::read_to_string(file(&format!("{name}.m3u8"))).unwrap();
        assert_eq!(lengths(&list), lengths(&ffmpeg), "{name}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn counts_an_mp4_tracks_first_mpeg_frame_as_ffmpeg_does() {
    // MP2 at 22.05 kHz in MP4, named MP3. Where every sample lasts 1,152 in the track's table,
    // ffmpeg's list counts a segment's first frame as stored, 1,152 samples; where the last
    // lasts less, as MP3's frame, 576, as in Matroska. Its first frame is at -481 samples.
    for (source, name, starts) in [
        (
            "audio-mp2.mp4",
            "audio-mp2-mp4",
            "-21814059,978185941,1978185941",
        ),
        (
            "audio-mp2-short.mp4",
            "audio-mp2-short-mp4",
            "-21814059,978185941",
        ),
    ] {
        let dir = scratch(name);
        let path = file(source);
        let out = pieria(&[
            "remux".as_ref(),
            path.as_os_str(),
            dir.as_os_str(),
            "--audio".as_ref(),
            "0".as_ref(),
            "--starts".as_ref(),
            starts.as_ref(),
        ]);
        assert!(out.status.success(), "{name}: {:?}", out.stderr);
        let theirs: Vec<Vec<u8>> = (0..)
            .map_while(|n| std::fs::read(file(&format!("{name}.{n}.ts"))).ok())
            .collect();
        assert_eq!(theirs.len(), starts.split(',').count(), "{name}");
        for (n, theirs) in theirs.iter().enumerate() {
            let ours = std::fs::read(dir.join(format!("seg{n}.ts"))).unwrap();
            assert!(ours == without_service_table(theirs), "{name}, segment {n}");
        }
        let list = std::fs::read_to_string(dir.join("segments.m3u8")).unwrap();
        let ffmpeg = std::fs::read_to_string(file(&format!("{name}.m3u8"))).unwrap();
        assert_eq!(lengths(&list), lengths(&ffmpeg), "{name}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn a_copy_from_a_later_segment_writes_the_same_frames_from_there() {
    let (source, name, starts) = FILES[0];
    let dir = scratch("from-1");
    let path = file(source);
    let out = pieria(&[
        "remux".as_ref(),
        path.as_os_str(),
        dir.as_os_str(),
        "--audio".as_ref(),
        "0".as_ref(),
        "--starts".as_ref(),
        starts.as_ref(),
        "--from".as_ref(),
        "1".as_ref(),
    ]);
    assert!(out.status.success(), "{:?}", out.stderr);
    assert!(!dir.join("seg0.ts").exists());
    // The same packets as ffmpeg's, but for the continuity counters, which start again at 0.
    let counters_cleared = |ts: &[u8]| -> Vec<u8> {
        ts.chunks(188)
            .flat_map(|p| {
                let mut p = p.to_vec();
                p[3] &= 0xF0;
                p
            })
            .collect()
    };
    for n in 1..3 {
        let ours = std::fs::read(dir.join(format!("seg{n}.ts"))).unwrap();
        let theirs = std::fs::read(file(&format!("{name}.{n}.ts"))).unwrap();
        assert_eq!(
            counters_cleared(&ours),
            counters_cleared(&without_service_table(&theirs)),
            "segment {n}"
        );
    }
    let list = std::fs::read_to_string(dir.join("segments.m3u8")).unwrap();
    assert!(list.contains("#EXT-X-MEDIA-SEQUENCE:1\n") && !list.contains("seg0.ts"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn refuses_an_audio_only_copy_it_cant_make() {
    let dir = scratch("refused");
    let video =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../pieria-remux/tests/files/h264-bframes.mkv");
    for (path, stream, extra, code) in [
        // A stream that isn't audio, one the file doesn't have, fMP4, and Dolby Vision.
        (video.clone(), "0", None, 2),
        (file("audio-aac.mkv"), "1", None, 2),
        (file("audio-aac.mkv"), "0", Some("fmp4"), 4),
        (file("audio-aac.mkv"), "0", Some("--dolby-vision"), 2),
        (file("audio-aac.mkv"), "0", Some("--dolby-vision-81"), 2),
    ] {
        let mut args: Vec<&std::ffi::OsStr> = vec![
            "remux".as_ref(),
            path.as_os_str(),
            dir.as_os_str(),
            "--audio".as_ref(),
            stream.as_ref(),
            "--starts".as_ref(),
            "0".as_ref(),
        ];
        match extra {
            Some(flag) if flag.starts_with("--") => args.push(flag.as_ref()),
            Some(format) => args.extend([std::ffi::OsStr::new("--format"), format.as_ref()]),
            None => {}
        }
        let out = pieria(&args);
        assert_eq!(out.status.code(), Some(code), "{path:?} {stream} {extra:?}");
    }
    assert!(!dir.exists(), "nothing written");
}

#[test]
fn fails_when_a_start_would_leave_its_segment_missing() {
    // Hosts list every segment from the starts and wait for each file: no frame of the
    // 2.5 s file is shown between 10 and 20 ms, nor after 9 s.
    let path = file("audio-aac.mkv");
    for (starts, from) in [
        ("-23000000,0,10000000,20000000,30000000", "0"),
        ("-23000000,977000000,9000000000", "0"),
        ("-23000000,977000000,9000000000", "2"),
    ] {
        let dir = scratch(&format!("missing-{from}"));
        let out = pieria(&[
            "remux".as_ref(),
            path.as_os_str(),
            dir.as_os_str(),
            "--audio".as_ref(),
            "0".as_ref(),
            "--starts".as_ref(),
            starts.as_ref(),
            "--from".as_ref(),
            from.as_ref(),
        ]);
        assert_eq!(out.status.code(), Some(5), "{starts} from {from}");
        let list = std::fs::read_to_string(dir.join("segments.m3u8")).unwrap_or_default();
        assert!(
            !list.contains("#EXT-X-ENDLIST"),
            "{starts}: not listed as done"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn a_copy_with_video_fails_too_when_a_start_isnt_a_keyframe_it_meets() {
    // Keyframes at 0 and 2 s: 1 s isn't one, and 9 s is past the end.
    let path = file("h264-bframes.mkv");
    for starts in ["0,1000000000,2000000000", "0,2000000000,9000000000"] {
        let dir = scratch("video-missing");
        let out = pieria(&[
            "remux".as_ref(),
            path.as_os_str(),
            dir.as_os_str(),
            "--video".as_ref(),
            "0".as_ref(),
            "--starts".as_ref(),
            starts.as_ref(),
        ]);
        assert_eq!(out.status.code(), Some(5), "{starts}");
        let list = std::fs::read_to_string(dir.join("segments.m3u8")).unwrap_or_default();
        assert!(!list.contains("#EXT-X-ENDLIST"), "{starts}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
