//! Each video stream's average and base frame rates, checked against ffprobe's `avg_frame_rate`
//! and `r_frame_rate` for the same committed files (`rates-ffprobe.txt`): variable frame rates
//! in MP4, transport streams presented at another rate than their codec's timing gives,
//! interlaced video a field apart, pulldown, and Matroska frame durations.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

#[allow(dead_code, reason = "these files' audio isn't looked at")]
mod common;

use common::{report, video};

/// Where ffprobe works out a rate that Pieria doesn't give: a Matroska track without
/// `DefaultDuration`, whose average ffprobe estimates from the frames it reads, and H.264 in a
/// transport stream whose timing doesn't say it's fixed and whose packets keep to another
/// rate (its times doubled by hand), where ffprobe follows the codec's timing as it doesn't
/// for a variable-rate stream's clock.
const ESTIMATED: &[&str] = &["rates-unset.mkv", "rates-slow.ts"];

/// The files whose base rate is checked too: those whose frames keep to one duration, or
/// whose presentation times differ from their codec's timing.
const BASE_CHECKED: &[&str] = &[
    "rates-vfr.mp4",
    "rates-slow.ts",
    "rates-slow-hevc.ts",
    "rates-untimed-hevc.ts",
    "rates-fields.ts",
    "rates-unset.mkv",
    "pieria-avi/tests/files/h264-aac.avi",
    "vc1-advanced.ts",
];

/// `n/d` as ffprobe prints it, `0/0` for none.
fn rate(text: &str) -> Option<(u64, u64)> {
    let (n, d) = text.split_once('/').unwrap();
    let (n, d) = (n.parse().unwrap(), d.parse().unwrap());
    (d != 0).then_some((n, d))
}

#[test]
fn gives_the_frame_rates_ffprobe_gives() {
    let text = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/rates-ffprobe.txt"),
    )
    .unwrap();
    let mut checked = 0;
    for line in text.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        let (path, average, base) = (fields[0], rate(fields[1]), rate(fields[2]));
        let r = match path.split_once("/tests/files/") {
            Some((crate_name, name)) => report(crate_name, name),
            None => report("pieria-probe", path),
        };
        let v = video(&r, 0);
        if ESTIMATED.contains(&path) {
            assert_eq!(v.average_frame_rate, None, "{path}");
        } else {
            assert_eq!(v.average_frame_rate, average, "{path}");
        }
        if BASE_CHECKED.contains(&path) {
            assert_eq!(v.frame_rate, base, "{path}");
        }
        checked += 1;
    }
    assert_eq!(checked, 16);
}

#[test]
fn reads_hevc_timing_from_its_sequence_parameter_set() {
    // Presented every 80 ms; the VUI's timing says 25 frames a second, and ffprobe's average
    // follows it.
    let r = report("pieria-probe", "rates-slow-hevc.ts");
    assert_eq!(video(&r, 0).average_frame_rate, Some((25, 1)));
    assert_eq!(video(&r, 0).frame_rate, Some((25, 2)));
}

#[test]
fn gives_no_average_for_a_variable_rate_h264_clock_in_a_transport_stream() {
    // x264's variable-rate stream at 24 frames a second, one frame 20 ms late, whose timing is
    // a 1/1000 s clock not said to be fixed: the codec's rate (1000/1) isn't the packets'.
    let r = report("pieria-probe", "rates-vfr-clock.ts");
    assert_eq!(video(&r, 0).average_frame_rate, None);
}

#[test]
fn takes_an_h264_rate_its_packets_agree_with_in_a_transport_stream() {
    // x264's constant 24 frames a second, its timing not said to be fixed, as x264 writes it.
    let r = report("pieria-probe", "rates-cfr-clock.ts");
    assert_eq!(video(&r, 0).average_frame_rate, Some((24, 1)));
}
