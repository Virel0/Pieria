//! Files whose container says how much of the decoded start isn't heard in ways of its own,
//! against ffmpeg's decode of them (`tests/files/make.sh` made both).

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;
use std::path::PathBuf;

use pieria_audio::{Audio, each_block};
use pieria_core::Limits;

fn path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name)
}

/// The first channel of the file `name`.
fn first_channel(name: &str) -> Vec<f32> {
    let file = std::fs::File::open(path(name)).unwrap();
    let mut out = Vec::new();
    each_block(&file, None, &Limits::default(), |audio, _| {
        let Audio::Float(b) = audio else {
            panic!("{name}: whole numbers from a lossy codec")
        };
        out.extend(&b.samples[..b.len]);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    out
}

#[test]
fn the_start_that_isnt_heard_is_dropped_once() {
    // ffmpeg gives as many of the first. Of the second it gives 11,264, whole frames, where the
    // last one's time, 785 of 1,024, makes the 11,025 that were encoded.
    let lengths = [("vorbis-delay.mka", 11_072), ("aac-delay-moov.mp4", 11_025)];
    let text = std::fs::read_to_string(path("delays.txt")).unwrap();
    assert_eq!(text.lines().count(), lengths.len());
    for (line, (name, samples)) in text.lines().zip(lengths) {
        let points = line.strip_prefix(name).unwrap().split_whitespace();
        let ours = first_channel(name);
        assert_eq!(ours.len(), samples, "{name}");
        for (at, point) in points.enumerate().map(|(i, p)| (i * 234, p)) {
            let off = (ours[at] - point.parse::<f32>().unwrap()).abs();
            assert!(off < 5e-5, "{name}: sample {at} is {off} off");
        }
    }
}
