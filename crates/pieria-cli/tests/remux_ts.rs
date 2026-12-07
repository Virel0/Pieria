//! Runs `pieria remux` with video into MPEG-TS on files `pieria-remux`'s `tests/files/make.sh`
//! made, every keyframe a start, from the start and from a later keyframe, and checks each
//! segment against the chunk ffmpeg's HLS muxer made of the same file with Melete's copy
//! options, byte for byte.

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

/// Copies `source` with every keyframe, at `starts` (nanoseconds), starting a segment, from
/// segment `from` on, and compares each segment with ffmpeg's chunks, `NAME.N.ts`, numbered
/// from 0.
fn check(source: &str, name: &str, starts: &str, from: usize) {
    let dir = std::env::temp_dir().join(format!("pieria-remux-ts-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = file(source);
    let out = Command::new(env!("CARGO_BIN_EXE_pieria"))
        .args(["remux".as_ref(), path.as_os_str(), dir.as_os_str()])
        .args(["--video", "0", "--audio", "1", "--starts", starts])
        .args(["--from", &from.to_string()])
        .output()
        .unwrap();
    assert!(out.status.success(), "{name}: {:?}", out.stderr);
    let theirs: Vec<Vec<u8>> = (0..)
        .map_while(|n| std::fs::read(file(&format!("{name}.{n}.ts"))).ok())
        .collect();
    assert_eq!(
        theirs.len() + from,
        starts.split(',').count(),
        "{name}: ffmpeg's chunks"
    );
    for (n, theirs) in theirs.iter().enumerate() {
        let ours = std::fs::read(dir.join(format!("seg{}.ts", n + from))).unwrap();
        assert!(ours == without_service_table(theirs), "{name}, chunk {n}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn counts_audio_in_samples_as_ffmpeg_does() {
    // AAC at 44.1 kHz in Matroska, stored in milliseconds: ffmpeg counts samples from the first
    // frame, and in its copy from a later keyframe, from the first frame after that keyframe.
    let starts = "0,1000000000,2000000000";
    check("h264-aac.mkv", "h264-aac-mkv", starts, 0);
    check("h264-aac.mkv", "h264-aac-mkv-from1", starts, 1);
}

#[test]
fn places_laced_audio_as_ffmpeg_does() {
    // E-AC-3, whose stored times ffmpeg keeps, laced four frames to a block.
    check(
        "video-laced.mkv",
        "video-laced-mkv",
        "0,1000000000,2000000000",
        0,
    );
}

#[test]
fn writes_und_for_an_mp4_track_that_says_so() {
    // The audio track's language is `und`: ffmpeg's program map carries it.
    check("h264-bframes.mp4", "h264-bframes-mp4", "0,2000000000", 0);
}
