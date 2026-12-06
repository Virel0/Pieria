//! Finds the silences in the files `tests/files/make.sh` makes and checks them against
//! ffmpeg's `silencedetect` reports in `reference.txt`, to the sample.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;
use std::path::PathBuf;

use pieria_audio::Audio;
use pieria_core::Limits;
use pieria_silence::{Detector, noise_level};

fn folder() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/files")
}

/// The silences in `name` with `silencedetect`'s options `opts`, as start and end in seconds.
fn find(name: &str, opts: &str) -> Vec<f64> {
    let (mut noise, mut seconds) = (0.0, 0.0);
    for part in opts.split(':') {
        let (k, v) = part.split_once('=').unwrap();
        match k {
            "n" => noise = noise_level(v).unwrap(),
            "d" => seconds = v.parse().unwrap(),
            _ => panic!("{k}"),
        }
    }
    let file = std::fs::File::open(folder().join(name)).unwrap();
    let mut detector: Option<(Detector, u32)> = None;
    pieria_audio::each_block(&file, None, &Limits::default(), |audio, _| {
        let rate = match audio {
            Audio::Int(b) => b.sample_rate,
            Audio::Float(b) => b.sample_rate,
        };
        let (d, _) =
            detector.get_or_insert_with(|| (Detector::new(noise, seconds, rate).unwrap(), rate));
        match audio {
            Audio::Int(b) => d.integers(b),
            Audio::Float(b) => d.floats(b),
        }
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    let (d, rate) = detector.unwrap();
    d.finish()
        .iter()
        .flat_map(|s| [s.start, s.end])
        .map(|n| n as f64 / f64::from(rate))
        .collect()
}

#[test]
fn finds_the_silences_silencedetect_finds() {
    let reference = std::fs::read_to_string(folder().join("reference.txt")).unwrap();
    let mut checked = 0;
    for line in reference.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let want: Vec<f64> = fields[2..].iter().map(|t| t.parse().unwrap()).collect();
        let got = find(fields[0], fields[1]);
        assert_eq!(got.len(), want.len(), "{line}: {got:?}");
        for (g, w) in got.iter().zip(&want) {
            // ffmpeg prints six significant digits; a sample at 4 kHz is 0.00025 s.
            assert!((g - w).abs() < 1e-5, "{line}: {got:?}");
        }
        checked += 1;
    }
    assert_eq!(checked, 6);
}
