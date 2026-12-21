//! Video whose configuration record leaves its parameter sets to the stream, checked against
//! what ffprobe gives for the same committed files (`in-stream-ffprobe.txt`): the size its
//! stream's own headers give, and a record of 7 bytes (H.264) or 4 (AV1), with none in it.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

#[allow(dead_code, reason = "these files' audio isn't looked at")]
mod common;

use common::{report, video};

#[test]
fn tells_parameter_sets_left_to_the_stream() {
    let text = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/in-stream-ffprobe.txt"),
    )
    .unwrap();
    let lines: Vec<&str> = text.lines().collect();
    for pair in lines.chunks(2) {
        let (name, fields) = (pair[0], pair[1]);
        let fields: Vec<u32> = fields.split(',').map(|f| f.parse().unwrap()).collect();
        let r = report("pieria-probe", name);
        let v = video(&r, 0);
        assert!(v.parameter_sets_in_stream_only, "{name}");
        // The size from the first frame's own parameter sets, as ffprobe gives it.
        assert_eq!((v.width, v.height), (fields[0], fields[1]), "{name}");
        // ffprobe's extradata is the bare record: no parameter sets in it.
        assert!(fields[2] <= 7, "{name}");
    }
}

#[test]
fn leaves_records_holding_their_parameter_sets_unflagged() {
    for (crate_name, name) in [
        ("pieria-mp4", "h264-aac-text.mp4"),
        ("pieria-mkv", "h264-aac-srt.mkv"),
        ("pieria-mkv", "av1-opus.webm"),
        ("pieria-cli", "av1-access-256x144.mp4"),
    ] {
        let r = report(crate_name, name);
        assert!(!video(&r, 0).parameter_sets_in_stream_only, "{name}");
    }
}

#[test]
fn tells_records_with_other_obus_or_in_matroska_too() {
    // An `av1C` whose only configuration OBU is padding, and H.264 in Matroska whose codec
    // private data holds no parameter sets: both flagged, their size from the first frame, as
    // ffprobe gives it (`in-stream-records-ffprobe.txt`).
    let text = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/files/in-stream-records-ffprobe.txt"),
    )
    .unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 4);
    for pair in lines.chunks(2) {
        let (name, fields) = (pair[0], pair[1]);
        let fields: Vec<u32> = fields.split(',').map(|f| f.parse().unwrap()).collect();
        let r = report("pieria-probe", name);
        let v = video(&r, 0);
        assert!(v.parameter_sets_in_stream_only, "{name}");
        assert_eq!((v.width, v.height), (fields[0], fields[1]), "{name}");
        assert!(v.profile.is_some(), "{name}");
    }
}
