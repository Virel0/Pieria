//! Runs `pieria remux` on MP3 in MP4, which `pieria-remux`'s `tests/files/make.sh` made, alone
//! and beside H.264, and checks each segment against the one ffmpeg's HLS muxer made of the same
//! file with Melete's copy options, byte for byte, and an audio-only copy's list against
//! ffmpeg's.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::path::{Path, PathBuf};
use std::process::Command;

fn file(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-remux/tests/files")
        .join(name)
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

/// Copies `source` with `args` and compares segment n with ffmpeg's `NAME.n.ts`; gives the
/// folder written.
fn check(source: &str, name: &str, args: &[&str]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pieria-remux-mp3-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = file(source);
    let out = Command::new(env!("CARGO_BIN_EXE_pieria"))
        .args(["remux".as_ref(), path.as_os_str(), dir.as_os_str()])
        .args(args)
        .output()
        .unwrap();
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
    dir
}

#[test]
fn copies_mpeg_2_audio_from_mp4_alone_as_ffmpeg_does() {
    // Object type 0x69, at 22.05 kHz: the first frame at -1,105 samples, and every second on.
    let starts = "-50113379,949886621,1949886621";
    let dir = check(
        "audio-mp3-22k.mp4",
        "audio-mp3-22k-mp4",
        &["--audio", "0", "--starts", starts],
    );
    let list = std::fs::read_to_string(dir.join("segments.m3u8")).unwrap();
    let ffmpeg = std::fs::read_to_string(file("audio-mp3-22k-mp4.m3u8")).unwrap();
    assert_eq!(lengths(&list), lengths(&ffmpeg));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn copies_mpeg_1_audio_from_mp4_beside_video_as_ffmpeg_does() {
    // Object type 0x6B, at 44.1 kHz, beside H.264 with a keyframe every second.
    let starts = "0,1000000000,2000000000";
    let dir = check(
        "h264-mp3.mp4",
        "h264-mp3-mp4",
        &["--video", "0", "--audio", "1", "--starts", starts],
    );
    let _ = std::fs::remove_dir_all(&dir);
}
