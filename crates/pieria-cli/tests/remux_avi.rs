//! Runs `pieria keyframes` and `pieria remux` on AVI files `pieria-avi`'s `tests/files/make.sh`
//! made: H.264 is copied into MPEG-TS and fMP4 segments at the keyframes the first lists, and
//! MPEG-4 Part 2, which neither segment format takes here, is refused as unsupported.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::path::{Path, PathBuf};
use std::process::Command;

fn file(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-avi/tests/files")
        .join(name)
}

fn pieria(args: &[&std::ffi::OsStr]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_pieria"))
        .args(args)
        .output()
        .unwrap()
}

/// The keyframes' presentation times `pieria keyframes` lists, joined for `--starts`.
fn starts(name: &str) -> String {
    let out = pieria(&["keyframes".as_ref(), file(name).as_os_str()]);
    assert!(out.status.success());
    let list: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let times: Vec<String> = list["keyframes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| k["pts_ns"].to_string())
        .collect();
    times.join(",")
}

#[test]
fn copies_h264_at_the_keyframes_listed_into_both_formats() {
    // ffprobe: keyframes at frames 0 and 8 of 30000/1001 fps.
    let starts = starts("h264-aac.avi");
    assert_eq!(starts, "0,266933333");
    for (format, first) in [("ts", "seg0.ts"), ("fmp4", "init.mp4")] {
        let dir =
            std::env::temp_dir().join(format!("pieria-remux-avi-{}-{format}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let out = pieria(&[
            "remux".as_ref(),
            file("h264-aac.avi").as_os_str(),
            dir.as_os_str(),
            "--video".as_ref(),
            "0".as_ref(),
            "--audio".as_ref(),
            "1".as_ref(),
            "--starts".as_ref(),
            starts.as_ref(),
            "--format".as_ref(),
            format.as_ref(),
            "--offset-ms".as_ref(),
            "10000".as_ref(),
        ]);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let list = std::fs::read_to_string(dir.join("segments.m3u8")).unwrap();
        assert!(dir.join(first).exists());
        assert_eq!(list.matches("#EXTINF").count(), 2, "{list}");
        assert!(list.ends_with("#EXT-X-ENDLIST\n"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn refuses_mpeg4_part_2() {
    let dir = std::env::temp_dir().join(format!("pieria-remux-avi-{}-mpeg4", std::process::id()));
    let out = pieria(&[
        "remux".as_ref(),
        file("mpeg4-ac3.avi").as_os_str(),
        dir.as_os_str(),
        "--video".as_ref(),
        "0".as_ref(),
        "--starts".as_ref(),
        "0".as_ref(),
        "--format".as_ref(),
        "fmp4".as_ref(),
    ]);
    assert_eq!(out.status.code(), Some(4));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn copies_files_whose_parameter_sets_come_only_with_the_first_keyframe() {
    // The keyframes listed are where the copy puts them, so every segment they start is
    // written: open-GOP H.264 at frames 0, 12 and 24, HEVC at frames 0 and 6, of 25 fps.
    for (name, expected) in [
        ("h264-first-sets.avi", "0,480000000,960000000"),
        ("hevc-first-sets.avi", "0,240000000"),
    ] {
        let starts = starts(name);
        assert_eq!(starts, expected, "{name}");
        for format in ["ts", "fmp4"] {
            let dir = std::env::temp_dir().join(format!(
                "pieria-remux-avi-{}-{name}-{format}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            let out = pieria(&[
                "remux".as_ref(),
                file(name).as_os_str(),
                dir.as_os_str(),
                "--video".as_ref(),
                "0".as_ref(),
                "--starts".as_ref(),
                starts.as_ref(),
                "--format".as_ref(),
                format.as_ref(),
                "--offset-ms".as_ref(),
                "10000".as_ref(),
            ]);
            assert!(
                out.status.success(),
                "{name}, {format}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            let list = std::fs::read_to_string(dir.join("segments.m3u8")).unwrap();
            let segments = expected.split(',').count();
            assert_eq!(list.matches("#EXTINF").count(), segments, "{name}: {list}");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}
