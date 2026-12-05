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

/// A new, empty folder for one test's output.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pieria-cli-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// The files named, joined into one.
fn joined(dir: &Path, names: &[&str]) -> Vec<u8> {
    names
        .iter()
        .flat_map(|n| std::fs::read(dir.join(n)).unwrap())
        .collect()
}

#[test]
fn copies_h264_into_ts_segments_and_hevc_into_fmp4_ones() {
    for (name, fmp4, offset_ns) in [
        ("h264-bframes.mkv", false, 1_400_000_000),
        ("h264-bframes.mp4", false, 1_400_000_000),
        ("hevc-open-gop.mkv", true, 10_000_000_000),
        ("hevc-open-gop.mp4", true, 10_000_000_000),
    ] {
        let path = file("pieria-remux", name);
        let dir = scratch(name);
        let mut args: Vec<&std::ffi::OsStr> = vec![
            "remux".as_ref(),
            path.as_os_str(),
            dir.as_os_str(),
            "--video".as_ref(),
            "0".as_ref(),
            "--audio".as_ref(),
            "1".as_ref(),
            "--starts".as_ref(),
            "0,2000000000".as_ref(),
        ];
        if fmp4 {
            args.extend([
                std::ffi::OsStr::new("--offset-ms"),
                std::ffi::OsStr::new("10000"),
            ]);
        }
        let out = pieria(&args);
        assert!(out.status.success(), "{name}: {:?}", out.stderr);
        let list = std::fs::read_to_string(dir.join("segments.m3u8")).unwrap();
        let ext = if fmp4 { "m4s" } else { "ts" };
        let segments: Vec<String> = list
            .lines()
            .filter(|l| !l.starts_with('#'))
            .map(String::from)
            .collect();
        assert_eq!(
            segments,
            [format!("seg0.{ext}"), format!("seg1.{ext}")],
            "{name}"
        );
        assert!(list.ends_with("#EXT-X-ENDLIST\n"), "{name}");
        assert_eq!(list.contains("init.mp4"), fmp4, "{name}");
        // Joined, the segments read as one file with both streams and the two keyframes, at
        // 0 and 2 s on the source's timeline, moved on as ffmpeg's copies are.
        let mut parts: Vec<&str> = Vec::new();
        if fmp4 {
            parts.push("init.mp4");
        }
        let names: Vec<String> = segments.clone();
        parts.extend(names.iter().map(String::as_str));
        let whole = joined(&dir, &parts);
        let report = probe(whole.as_slice(), &Limits::default()).unwrap();
        assert_eq!(report.streams.len(), 2, "{name}");
        let keys = pieria_probe::keyframes(whole.as_slice(), &Limits::default(), Some(0)).unwrap();
        let times: Vec<i64> = keys.keyframes.iter().map(|k| k.pts_ns).collect();
        assert_eq!(times, [offset_ns, offset_ns + 2_000_000_000], "{name}");
        // From the second segment: only that segment is written.
        let restart = scratch(&format!("{name}-from-1"));
        let mut again = args.clone();
        again[2] = restart.as_os_str();
        again.extend([std::ffi::OsStr::new("--from"), std::ffi::OsStr::new("1")]);
        assert!(pieria(&again).status.success(), "{name}");
        let list = std::fs::read_to_string(restart.join("segments.m3u8")).unwrap();
        assert!(list.contains(&format!("seg1.{ext}")) && !list.contains(&format!("seg0.{ext}")));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&restart);
    }
}

#[test]
fn refuses_a_copy_it_cant_make_with_status_4() {
    // Transport streams have no index to start a copy from.
    let path = file("pieria-ts", "hevc-ac3.m2ts");
    let dir = scratch("ts-input");
    let out = pieria(&[
        "remux".as_ref(),
        path.as_os_str(),
        dir.as_os_str(),
        "--video".as_ref(),
        "0".as_ref(),
        "--starts".as_ref(),
        "0".as_ref(),
    ]);
    assert_eq!(out.status.code(), Some(4));
    let _ = std::fs::remove_dir_all(&dir);
}
