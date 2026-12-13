use std::path::PathBuf;

use super::*;
use crate::stills::reading::tests::file;

fn args(text: &str) -> Vec<OsString> {
    text.split_whitespace().map(OsString::from).collect()
}

#[test]
fn reads_its_options() {
    let o = options(&args("in.ts")).unwrap();
    assert_eq!(
        (o.start_ns, o.length_ns, o.threshold, o.width),
        (0, None, 32, 160)
    );
    let o = options(&args(
        "--start 12.5 in.ts 2 --length 30 --threshold 40 --width 320",
    ))
    .unwrap();
    assert_eq!(
        (o.start_ns, o.length_ns),
        (12_500_000_000, Some(30_000_000_000))
    );
    assert_eq!((o.stream, o.threshold, o.width), (Some(2), 40, 320));
    for wrong in [
        "",
        "a b c",
        "in --start",
        "in --start -1",
        "in --width 161",
        "in --threshold 300",
    ] {
        assert_eq!(options(&args(wrong)), None, "{wrong}");
    }
}

#[test]
fn rounds_each_time_to_its_second_halves_up() {
    assert_eq!(tick(0), 0);
    assert_eq!(tick(499_999_999), 0);
    assert_eq!(tick(500_000_000), 1);
    assert_eq!(tick(1_499_999_999), 1);
    assert_eq!(tick(12_460_000_000), 12);
}

/// The windows `make.sh` measured with ffmpeg, and each second's `t` and `pblack`.
fn ffmpeg_windows() -> Vec<(String, String, Vec<Second>)> {
    let path = PathBuf::from(file("mpeg2-share-96x64.blackframe"));
    let text = std::fs::read_to_string(path).unwrap();
    text.lines()
        .map(|line| {
            let (window, seconds) = line.split_once(':').unwrap();
            let (start, length) = window.split_once(' ').unwrap();
            let seconds = seconds
                .split_whitespace()
                .map(|s| {
                    let (t, p) = s.split_once('=').unwrap();
                    Second {
                        t: t.parse().unwrap(),
                        pblack: p.parse().unwrap(),
                    }
                })
                .collect();
            (start.to_owned(), length.to_owned(), seconds)
        })
        .collect()
}

#[test]
fn measures_the_frames_ffmpeg_measures() {
    // Each frame's black share names it, so equal values mean the same frames were measured.
    for name in ["mpeg2-share-96x64.mkv", "mpeg2-share-96x64.ts"] {
        for (start, length, want) in ffmpeg_windows() {
            let mut command = vec![file(name)];
            command.extend(args(&format!("--start {start} --length {length}")));
            let report = measure(&options(&command).unwrap()).unwrap();
            assert_eq!(report.frames, want, "{name} from {start} for {length}");
            assert_eq!(
                (report.width, report.height, report.decoder),
                (160, 106, "cpu")
            );
        }
    }
}
