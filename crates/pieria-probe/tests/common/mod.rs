//! What the file tests share: describing a test file, and a stream's details by kind.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use pieria_core::Limits;
use pieria_probe::{Audio, Details, Report, Video, probe};

/// The report for `name` among `crate_name`'s test files.
pub fn report(crate_name: &str, name: &str) -> Report {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(crate_name)
        .join("tests/files")
        .join(name);
    let file = std::fs::File::open(path).unwrap();
    probe(&file, &Limits::default()).unwrap()
}

/// Stream `i`'s video details.
pub fn video(r: &Report, i: usize) -> &Video {
    match &r.streams[i].details {
        Details::Video(v) => v,
        other => panic!("not video: {other:?}"),
    }
}

/// Stream `i`'s audio details.
pub fn audio(r: &Report, i: usize) -> &Audio {
    match &r.streams[i].details {
        Details::Audio(a) => a,
        other => panic!("not audio: {other:?}"),
    }
}
