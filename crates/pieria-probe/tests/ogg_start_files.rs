//! An Ogg file's start, checked against ffprobe's `start_time` for the same committed files
//! (`start-ffprobe.txt`): Opus's from its first page, FLAC's 0, Vorbis's unknown.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

#[allow(
    dead_code,
    reason = "start times need neither common::video nor common::audio"
)]
mod common;

use common::report;

#[test]
fn starts_where_ffprobe_starts_opus_and_flac() {
    let text = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/start-ffprobe.txt"),
    )
    .unwrap();
    for line in text.lines() {
        let (name, seconds) = line.split_once(',').unwrap();
        let (whole, fraction) = seconds.split_once('.').unwrap();
        let micros: i64 =
            whole.parse::<i64>().unwrap() * 1_000_000 + fraction.parse::<i64>().unwrap();
        let start = report("pieria-probe", name).start_ns;
        if name.ends_with(".ogg") {
            // Vorbis: a packet's length takes its setup header's modes, which aren't read.
            assert_eq!(start, None, "{name}");
        } else {
            assert_eq!(start.map(|ns| ns / 1000), Some(micros), "{name}");
        }
    }
    // Every Ogg Opus and FLAC test file of the Ogg reader starts at 0, as ffprobe says.
    for name in ["opus.opus", "two-streams.opus", "flac.oga", "opus-51.opus"] {
        assert_eq!(report("pieria-ogg", name).start_ns, Some(0), "{name}");
    }
}
