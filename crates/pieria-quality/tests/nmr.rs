//! Scores the audio `tests/files/make.sh` makes and checks every number against
//! `nmr-reference.txt`, the scores a separate 64-bit NumPy implementation of the measure gave on
//! the same files, to within 0.001 dB (and the frame count exactly). Pieria's transform runs in
//! 32-bit floats, which moved the scores by under 0.0005 dB on 225 encoded signals
//! (`docs/decisions/nmr.md`).

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::path::PathBuf;

use pieria_core::{Limits, Threads};
use pieria_quality::{Audio, BAND_COUNT, noise};

fn folder() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/files")
}

#[test]
fn scores_match_the_reference_implementation() {
    let reference = std::fs::read_to_string(folder().join("nmr-reference.txt")).unwrap();
    let mut checked = 0;
    for line in reference.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        let [
            source,
            copy,
            channels,
            rate,
            delay,
            snr,
            nmr,
            bad,
            frames,
            bands @ ..,
        ] = &words[..]
        else {
            panic!("{line}");
        };
        let limits = Limits::default();
        let audio = Audio::new(
            channels.parse().unwrap(),
            rate.parse().unwrap(),
            delay.parse().unwrap(),
            &limits,
        )
        .unwrap();
        let a = std::fs::read(folder().join(source)).unwrap();
        let b = std::fs::read(folder().join(copy)).unwrap();
        for threads in [1, 3] {
            let got = noise(&a[..], &b[..], &audio, &limits, Threads::new(threads)).unwrap();
            assert_eq!(got.frames, frames.parse::<usize>().unwrap(), "{line}");
            assert_eq!(bands.len(), BAND_COUNT);
            let ours = [got.snr, got.nmr, got.bad]
                .into_iter()
                .chain(got.bands.map(Option::unwrap));
            let theirs = [snr, nmr, bad].into_iter().chain(bands);
            for (ours, theirs) in ours.zip(theirs) {
                let theirs: f64 = theirs.parse().unwrap();
                assert!((ours - theirs).abs() < 1e-3, "{copy}: {ours} {theirs}");
                checked += 1;
            }
        }
    }
    assert_eq!(checked, 2 * 2 * (3 + BAND_COUNT));
}
