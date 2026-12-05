//! Runs the built `pieria` command on test files from the other crates, as a host would.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use pieria_core::Limits;
use pieria_probe::{Report, probe};

fn file(crate_name: &str, name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(crate_name)
        .join("tests/files")
        .join(name)
}

fn pieria(args: &[&std::ffi::OsStr]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pieria"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn prints_each_containers_report_as_json_that_reads_back_the_same() {
    for (crate_name, name) in [
        ("pieria-mkv", "h264-aac-srt.mkv"),
        ("pieria-mp4", "h264-aac-text.mp4"),
        ("pieria-mp4", "h264-aac-fragmented.mp4"),
        ("pieria-ts", "hevc-ac3.m2ts"),
        ("pieria-headers", "dv-apple.mov"),
    ] {
        let path = file(crate_name, name);
        let out = pieria(&["probe".as_ref(), path.as_os_str()]);
        assert!(out.status.success(), "{name}");
        assert!(out.stderr.is_empty(), "{name}");
        let stdout = String::from_utf8(out.stdout).unwrap();
        assert_eq!(stdout.lines().count(), 1, "{name}: one line");
        let printed: Report = serde_json::from_str(&stdout).unwrap();
        let direct = probe(&std::fs::File::open(&path).unwrap(), &Limits::default()).unwrap();
        assert_eq!(printed, direct, "{name}");
    }
}

#[test]
fn names_codecs_containers_and_kinds_in_lower_case() {
    let path = file("pieria-mkv", "h264-aac-srt.mkv");
    let out = pieria(&["probe".as_ref(), path.as_os_str()]);
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(json["container"], "matroska");
    assert_eq!(json["streams"][0]["codec"], "h264");
    assert_eq!(json["streams"][0]["details"]["kind"], "video");
    assert_eq!(
        json["streams"][0]["details"]["profile_name"],
        "Constrained Baseline"
    );
    assert_eq!(json["streams"][1]["details"]["profile"], "aac_lc");
    assert_eq!(json["schema"], 1);
}

#[test]
fn says_by_its_status_why_it_couldnt_describe_a_file() {
    let dir = std::env::temp_dir().join(format!("pieria-cli-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // Not a media file: 4.
    let text = dir.join("notes.txt");
    std::fs::write(&text, b"just some text, not a media file").unwrap();
    // A Matroska file cut short: 5.
    let cut = dir.join("cut.mkv");
    let whole = std::fs::read(file("pieria-mkv", "h264-aac-srt.mkv")).unwrap();
    std::fs::write(&cut, &whole[..40]).unwrap();
    let missing = dir.join("missing.mkv");
    for (path, code) in [(&missing, 3), (&text, 4), (&cut, 5)] {
        let out = pieria(&["probe".as_ref(), path.as_os_str()]);
        assert_eq!(out.status.code(), Some(code), "{}", path.display());
        assert!(out.stdout.is_empty());
        let message = String::from_utf8(out.stderr).unwrap();
        assert!(message.starts_with("pieria: "));
        // The message never names the file.
        assert!(!message.contains(&*dir.to_string_lossy()));
    }
    assert_eq!(pieria(&["frobnicate".as_ref()]).status.code(), Some(2));
    let version = pieria(&["--version".as_ref()]);
    assert!(
        String::from_utf8(version.stdout)
            .unwrap()
            .starts_with("pieria ")
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn prints_a_video_streams_keyframes() {
    let path = file("pieria-ts", "hevc-ac3.m2ts");
    let out = pieria(&["keyframes".as_ref(), path.as_os_str()]);
    assert!(out.status.success());
    let printed: pieria_probe::KeyframeList = serde_json::from_slice(&out.stdout).unwrap();
    let direct = pieria_probe::keyframes(
        &std::fs::File::open(&path).unwrap(),
        &Limits::default(),
        None,
    )
    .unwrap();
    assert_eq!(printed, direct);
    assert_eq!(printed.keyframes.len(), 2);
    // A stream by its place, and one that isn't video: 4.
    let out = pieria(&["keyframes".as_ref(), path.as_os_str(), "0".as_ref()]);
    assert!(out.status.success());
    let out = pieria(&["keyframes".as_ref(), path.as_os_str(), "1".as_ref()]);
    assert_eq!(out.status.code(), Some(4));
    assert_eq!(
        pieria(&["keyframes".as_ref(), path.as_os_str(), "x".as_ref()])
            .status
            .code(),
        Some(2)
    );
}
