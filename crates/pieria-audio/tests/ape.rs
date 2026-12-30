//! Monkey's Audio files decode as `pieria-ape` decodes them, with their speakers, from any time
//! and on any number of threads.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;

use pieria_audio::Audio;
use pieria_core::{Limits, Threads};
use pieria_probe::Codec;
use pieria_probe::speakers::{C, L, LFE1, LS, R, RS};

fn open(name: &str) -> std::fs::File {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../pieria-ape/tests/files");
    std::fs::File::open(path.join(name)).unwrap()
}

/// The first channel's samples in `audio`, as bits.
fn first(audio: &Audio<'_>) -> Vec<i32> {
    match audio {
        Audio::Int(b) => b.samples[..b.len].to_vec(),
        Audio::Float(b) => b.samples[..b.len]
            .iter()
            .map(|s| s.to_bits() as i32)
            .collect(),
    }
}

#[test]
fn decodes_as_its_decoder_does_on_any_number_of_threads() {
    for name in [
        "stereo16-5.ape",
        "float-2.ape",
        "v399-frames.ape",
        "wrapped.ape",
    ] {
        let source = open(name);
        let limits = Limits::default();
        let file = pieria_ape::read(&source, &limits).unwrap();
        let mut expected = Vec::new();
        pieria_ape::each_block(&source, &file, &limits, Threads::ONE, 0, |s| {
            expected.extend(match s {
                pieria_ape::Samples::Int(b) => first(&Audio::Int(*b)),
                pieria_ape::Samples::Float(b) => first(&Audio::Float(*b)),
            });
            Ok(ControlFlow::Continue(()))
        })
        .unwrap();
        for threads in [1, 3] {
            let mut got = Vec::new();
            let decoded = pieria_audio::each_block_threaded(
                &source,
                None,
                &limits,
                Threads::new(threads),
                |audio, _| {
                    got.extend(first(audio));
                    Ok(ControlFlow::Continue(()))
                },
            )
            .unwrap();
            assert_eq!(decoded.codec, Codec::Ape);
            assert_eq!(decoded.samples, file.info.samples());
            assert!(got == expected, "{name} on {threads} threads");
        }
    }
}

#[test]
fn says_the_speakers_its_wav_header_named() {
    let mut seen = Vec::new();
    for name in ["mono16-2.ape", "stereo16-2.ape", "six-2.ape"] {
        pieria_audio::each_block(&open(name), None, &Limits::default(), |_, speakers| {
            seen.push(speakers.to_vec());
            Ok(ControlFlow::Break(()))
        })
        .unwrap();
    }
    assert_eq!(seen[0], [C]);
    assert_eq!(seen[1], [L, R]);
    assert_eq!(seen[2], [L, R, C, LFE1, LS, RS]);
}

#[test]
fn starts_at_the_sample_of_a_time() {
    let source = open("v399-frames.ape");
    let limits = Limits::default();
    let mut whole = Vec::new();
    let mut rate = 0;
    pieria_audio::each_block(&source, None, &limits, |audio, _| {
        if let Audio::Int(b) = audio {
            rate = u64::from(b.sample_rate);
        }
        whole.extend(first(audio));
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    let length_ns = whole.len() as u64 * 1_000_000_000 / rate;
    for from_ns in [0, 1, length_ns / 3, length_ns * 2 / 3, length_ns - 100_000] {
        let mut next = None;
        pieria_audio::each_block_from(
            &source,
            None,
            &limits,
            from_ns,
            |_| {},
            |audio, _, at| {
                let at = usize::try_from(at).unwrap();
                if next.is_none() {
                    assert_eq!(at as u64, from_ns * rate / 1_000_000_000);
                }
                let got = first(audio);
                assert!(whole[at..at + got.len()] == got, "from {from_ns}");
                next = Some(at + got.len());
                Ok(ControlFlow::Continue(()))
            },
        )
        .unwrap();
        assert_eq!(next, Some(whole.len()));
    }
}
