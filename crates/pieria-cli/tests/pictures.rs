//! Runs `pieria subtitles --pictures` on the picture subtitle test files of `pieria-subs`, in
//! each container, as a host would.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn file(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-subs/tests/files")
        .join(name)
}

fn pieria(args: &[&std::ffi::OsStr]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pieria"))
        .args(args)
        .output()
        .unwrap()
}

/// A fresh, empty folder for one test's pictures.
fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pieria-pictures-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The listed pictures of `name` in `dir`, after checking each listed file is a PNG of the
/// rectangle's size.
fn dump(name: &str, stream: Option<&str>, dir: &Path) -> serde_json::Value {
    let path = file(name);
    let mut args: Vec<&std::ffi::OsStr> = vec!["subtitles".as_ref(), path.as_os_str()];
    if let Some(stream) = stream {
        args.push(stream.as_ref());
    }
    args.extend(["--pictures".as_ref(), dir.as_os_str()]);
    let out = pieria(&args);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let listed: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    for picture in listed["pictures"].as_array().unwrap() {
        for rect in picture["rects"].as_array().unwrap() {
            let png = std::fs::read(dir.join(rect["file"].as_str().unwrap())).unwrap();
            assert_eq!(&png[1..4], b"PNG");
            assert_eq!(
                u64::from(u32::from_be_bytes(png[16..20].try_into().unwrap())),
                rect["width"]
            );
            assert_eq!(
                u64::from(u32::from_be_bytes(png[20..24].try_into().unwrap())),
                rect["height"]
            );
        }
    }
    listed
}

/// Each picture's start and end in milliseconds and its rectangles' count.
fn times(listed: &serde_json::Value) -> Vec<(i64, Option<i64>, usize)> {
    listed["pictures"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            (
                p["start_ns"].as_i64().unwrap() / 1_000_000,
                p["end_ns"].as_i64().map(|e| e / 1_000_000),
                p["rects"].as_array().unwrap().len(),
            )
        })
        .collect()
}

#[test]
fn dumps_pgs_from_matroska_and_blu_ray_transport_streams() {
    let dir = folder("pgs");
    let mkv = dump("pgs.mkv", None, &dir);
    // ffprobe: frames at 0, 1.5, 2.5, 3.5, 5 and 6 s, each until the next, with 2, 2, 1, 0, 1
    // and 0 rectangles; each ends where the next starts, and the last has no end.
    let expected = [
        (0, Some(1500), 2),
        (1500, Some(2500), 2),
        (2500, Some(3500), 1),
        (3500, Some(5000), 0),
        (5000, Some(6000), 1),
        (6000, None, 0),
    ];
    assert_eq!(times(&mkv), expected);
    assert_eq!(mkv["skipped"], 0);
    assert_eq!(mkv["skipped_pictures"], 0);
    assert_eq!(mkv["pictures"][0]["rects"][1]["forced"], true);
    assert_eq!(mkv["pictures"][0]["width"], 1920);
    // The transport stream starts at 1 s, so its times are the same from its start.
    let m2ts = dump("pgs.m2ts", None, &folder("pgs-m2ts"));
    assert_eq!(m2ts, mkv);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn dumps_dvb_from_matroska_and_transport_streams() {
    let dir = folder("dvb");
    let mkv = dump("dvb.mkv", None, &dir);
    // ffprobe: each picture lasts the page's 30-second time-out; each ends where the next
    // starts, the last after its time-out.
    assert_eq!(
        times(&mkv),
        [
            (0, Some(1500), 2),
            (1500, Some(1500), 0),
            (1500, Some(2500), 2),
            (2500, Some(2500), 0),
            (2500, Some(3500), 1),
            (3500, Some(5000), 0),
            (5000, Some(6000), 1),
            (6000, Some(36_000), 0),
        ]
    );
    // The time-outs (5 s, then 2 s) run past the next picture but for the fifth; the clear
    // page has no time-out, so no end.
    let ts = dump("dvb.ts", None, &folder("dvb-ts"));
    assert_eq!(
        times(&ts),
        [
            (0, Some(1500), 3),
            (1500, Some(2500), 1),
            (2500, Some(4000), 1),
            (4000, Some(6000), 0),
            (6000, Some(8000), 2),
            (11_000, None, 0),
        ]
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn dumps_vobsub_from_matroska_and_mp4() {
    let dir = folder("vobsub");
    let mkv = dump("vobsub.mkv", None, &dir);
    assert_eq!(
        times(&mkv),
        [
            (1000, Some(2479), 1),
            (3500, Some(5275), 1),
            (6000, Some(6568), 1),
            (8113, Some(9024), 1),
            (10_000, None, 1),
        ]
    );
    // ffmpeg's encoder's units in MP4 have the same times as in Matroska.
    let mp4 = dump("dvd.mp4", None, &folder("dvd-mp4"));
    let matroska = dump("dvd.mkv", None, &folder("dvd-mkv"));
    assert_eq!(times(&mp4), times(&matroska));
    assert_eq!(mp4["pictures"][0]["rects"][0]["forced"], true);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn refuses_text_streams_and_bad_arguments() {
    let dir = folder("refused");
    let text = file("text-tracks.mkv");
    let dumped = |path: &Path, stream: &str| {
        pieria(&[
            "subtitles".as_ref(),
            path.as_os_str(),
            stream.as_ref(),
            "--pictures".as_ref(),
            dir.as_os_str(),
        ])
    };
    assert_eq!(dumped(&text, "1").status.code(), Some(4));
    assert_eq!(dumped(&text, "9").status.code(), Some(4));
    assert_eq!(dumped(&text, "x").status.code(), Some(2));
    let missing = pieria(&[
        "subtitles".as_ref(),
        file("pgs.mkv").as_os_str(),
        "--pictures".as_ref(),
        dir.join("absent").as_os_str(),
    ]);
    assert_eq!(missing.status.code(), Some(1));
    let both = pieria(&[
        "subtitles".as_ref(),
        file("pgs.mkv").as_os_str(),
        "--pictures".as_ref(),
        dir.as_os_str(),
        "--to".as_ref(),
        "webvtt".as_ref(),
    ]);
    assert_eq!(both.status.code(), Some(2));
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    std::fs::remove_dir_all(&dir).unwrap();
}
