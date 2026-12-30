//! Runs `pieria keyframes` and `pieria remux` on ASF files `pieria-asf`'s `tests/files/make.sh` and
//! `shown.sh` made: H.264 and HEVC are copied into MPEG-TS and fMP4 segments at the keyframes the
//! first lists, and what AVI's copies don't take isn't taken from ASF either.

#![allow(clippy::unwrap_used, reason = "a test stops at the first surprise")]

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn file(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-asf/tests/files")
        .join(name)
}

/// Runs `pieria COMMAND INPUT`, then `rest`.
fn pieria(command: &str, input: &Path, rest: &[OsString]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pieria"))
        .arg(command)
        .arg(input)
        .args(rest)
        .output()
        .unwrap()
}

fn json(out: &Output) -> serde_json::Value {
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{error}");
    serde_json::from_slice(&out.stdout).unwrap()
}

/// Copies `name` into a folder of its own with `options`, and gives the folder.
fn remux(name: &str, options: &str) -> (Output, PathBuf) {
    let label: String = format!("{name}{options}")
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    let dir = std::env::temp_dir().join(format!("pieria-remux-asf-{}-{label}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut rest = vec![OsString::from(&dir)];
    rest.extend(options.split_whitespace().map(OsString::from));
    (pieria("remux", &file(name), &rest), dir)
}

#[test]
fn copies_h264_and_hevc_at_the_keyframes_listed() {
    // ffprobe's decoder: the keyframes' times; and the video's stream comes first.
    for (name, audio, starts) in [
        ("h264-aac.wmv", "--audio 1", [80, 400, 720]),
        ("shown/h264-silent.wmv", "", [80, 400, 720]),
        ("shown/hevc.wmv", "", [80, 400, 720]),
    ] {
        let list = json(&pieria("keyframes", &file(name), &[]));
        let keys = list["keyframes"].as_array().unwrap();
        let keys: Vec<i64> = keys.iter().map(|k| k["pts_ns"].as_i64().unwrap()).collect();
        assert_eq!(keys, starts.map(|ms| ms * 1_000_000), "{name}");
        let starts: Vec<String> = keys.iter().map(i64::to_string).collect();
        let starts = starts.join(",");
        for format in ["ts", "fmp4"] {
            let options = format!("--video 0 {audio} --starts {starts} --format {format}");
            let (out, dir) = remux(name, &options);
            let error = String::from_utf8_lossy(&out.stderr);
            assert!(out.status.success(), "{name}, {format}: {error}");
            let list = std::fs::read_to_string(dir.join("segments.m3u8")).unwrap();
            assert_eq!(list.matches("#EXTINF").count(), 3, "{name}: {list}");
            // A run from the second segment writes the same frames there as the whole one.
            let (out, dir_later) = remux(name, &format!("{options} --from 1"));
            assert!(out.status.success(), "{name}, {format}");
            if format == "ts" {
                let video = |dir: &Path| {
                    let all = json(&pieria("packets", &dir.join("seg1.ts"), &["0".into()]));
                    all["packets"].as_array().unwrap().clone()
                };
                // But for those shown before its keyframe, HEVC's after an open GOP.
                let mut whole = video(&dir);
                assert_eq!(whole.len(), 8, "{name}");
                let key = whole.first().unwrap()["pts_ns"].as_i64();
                whole.retain(|p| p["pts_ns"].as_i64() >= key);
                assert_eq!(video(&dir_later), whole, "{name}");
            }
            let _ = std::fs::remove_dir_all(&dir);
            let _ = std::fs::remove_dir_all(&dir_later);
        }
    }
}

#[test]
fn refuses_what_it_refuses_from_avi() {
    for (name, options) in [
        ("shown/mpeg4.wmv", "--video 0 --starts 0 --format fmp4"),
        ("shown/mpeg2.wmv", "--video 0 --starts 0 --format ts"),
        ("wmv2-wmav2.wmv", "--video 0 --starts 0 --format ts"),
    ] {
        let (out, dir) = remux(name, options);
        assert_eq!(out.status.code(), Some(4), "{name}");
        let _ = std::fs::remove_dir_all(&dir);
    }
    let out = std::env::temp_dir().join(format!("pieria-asf-{}.mkv", std::process::id()));
    let refused = pieria(
        "remux",
        &file("h264-aac.wmv"),
        &[out.clone().into(), "--format".into(), "mkv".into()],
    );
    assert_eq!(refused.status.code(), Some(4));
    assert!(!out.exists());
}
