//! Exercise the native decoder on local fixtures, including a generated stereo WAV.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "stop on a test failure"
)]

use serde_json::Value;
use std::path::Path;
use std::process::Command;

fn run(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_pieria"))
        .arg("audio-check")
        .args(args)
        .output()
        .unwrap()
}

fn report(args: &[&str]) -> Value {
    let out = run(args);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.stderr.is_empty());
    assert!(!String::from_utf8_lossy(&out.stdout).contains("private"));
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn a_stereo_clip_and_a_clean_window() {
    let folder = std::env::temp_dir().join(format!("pieria-audio-check-{}", std::process::id()));
    std::fs::create_dir(&folder).unwrap();
    let file = folder.join("private-example.wav");
    let path = file.to_str().unwrap();
    let mut bytes = b"RIFF".to_vec();
    let len = 48_000_u32 * 4;
    bytes.extend((36 + len).to_le_bytes());
    bytes.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
    bytes.extend(48_000_u32.to_le_bytes());
    bytes.extend(len.to_le_bytes());
    bytes.extend(b"\x04\0\x10\0data");
    bytes.extend(len.to_le_bytes());
    for i in 0..48_000 {
        bytes.extend(0_i16.to_le_bytes());
        bytes.extend(
            if (24_000..24_480).contains(&i) {
                i16::MAX
            } else {
                0
            }
            .to_le_bytes(),
        );
    }
    std::fs::write(&file, &bytes).unwrap();
    let json = report(&[path]);
    assert_eq!(json["channels"], 2);
    assert_eq!(json["samples_per_channel"], 48_000);
    assert!(
        json["evidence"]["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["kind"] == "near_full_scale"
                && f["channel"] == 1
                && f["start_ms"] == 500
                && f["end_ms"] == 510)
    );
    let json = report(&["--start-ms", "600", "--duration-ms", "50", path, "0"]);
    assert_eq!(json["samples_per_channel"], 2400);
    assert_eq!(json["evidence"]["findings"], serde_json::json!([]));
    let empty = run(&["--start-ms", "1400", "--duration-ms", "100", path]);
    assert!(!empty.status.success());
    assert!(empty.stdout.is_empty());
    let error = String::from_utf8_lossy(&empty.stderr);
    assert!(error.contains("no samples in this interval"), "{error}");
    assert!(!error.contains("private"));
    assert_eq!(std::fs::read(&file).unwrap(), bytes);
    std::fs::remove_file(file).unwrap();
    std::fs::remove_dir(folder).unwrap();
}

#[test]
fn a_movie_uses_the_selected_soundtrack_or_the_first_audio() {
    for extension in ["mkv", "mp4"] {
        let file = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("tests/files/av-late-audio-176x144.{extension}"));
        let path = file.to_str().unwrap();
        let json = report(&[path]);
        assert_eq!(json, report(&[path, "1"]));
        assert_eq!(json["sample_rate"], 48_000);
        assert_eq!(json["samples_per_channel"], 44_032);
        assert!(run(&[path, "0"]).stdout.is_empty());
    }
}

#[test]
fn failures_have_no_report_or_source_name() {
    for args in [
        &["--start-ms", "18446744073709551615", "private"][..],
        &["--duration-ms", "0", "private"],
        &["--duration-ms", "100", "--duration-ms", "100", "private"],
        &["--start-ms", "private"],
        &["private", "-1"],
        &["missing/private.wav"],
    ] {
        let out = run(args);
        assert!(!out.status.success());
        assert!(out.stdout.is_empty());
        assert!(!String::from_utf8_lossy(&out.stderr).contains("private"));
    }
}
